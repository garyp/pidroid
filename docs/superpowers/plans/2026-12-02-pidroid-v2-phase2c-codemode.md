# PiDroid v2 Phase 2c (Codemode) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The model can chain tools with one `codemode` script. Scripts run on a native QuickJS VM off the agent thread and survive a process kill by upstream's deterministic replay. Every capability a tool call needs reaches the user one way: the in-chat card. Extension code uses only standard APIs (plain `fetch`, the VFS) and contains no approval code. When a request inside a tool call needs the user, the core files the card itself and the request waits for the answer. This holds for every redirect hop and for the local-network card. `web_fetch` is built exactly like any extension, and a non-built-in copy of it behaves identically.

**Architecture:**

- **Upstream host side, unchanged.** Pi Durable's `createCodemodeExtension` provides the tool, the journal, replay and the prompt section. It runs with pi-codemode's `RemoteCodemodeSandbox`, whose `remote` is a PiDroid `CodemodeRemote` adapter. This is option A′ from the overview.
- **The adapter's other end is Rust.** It is a port of upstream's `serveCodemodeRemote` and of `vm.js` (`startVm`). It drives a fresh rquickjs runtime that evaluates upstream's own `PRELUDE_SOURCE`; the VM's only native function is the prelude's `bridge`.
- **Each script's VM runs in its own killable process (owner answer 9).** The process is fresh, never reused, and connected to the core by a pair of pipes. This copies the isolated converter's pattern:
  - **Android:** an `isolatedProcess` service.
  - **Desktop and tests:** a child binary.

  Stop, the compute-time limit and a cap breach kill the process outright, even in the middle of native work, which a thread cannot be stopped from (spike record P5). The journal stays in the main process.
- **Deterministic mode.** quickjs-wasi gets it from WASI hooks. PiDroid gets it from intrinsics without `WeakRef` and a small determinism layer evaluated before the prelude: the virtual clock, seeded `Math.random`, and UTC (owner answer 3).
- **The core asks; extensions do not (owner answers 1 and 4).** A tool's host calls are tied to its call by the standard `signal` (`fetch(url, { signal: context.abortSignal })`). Every capability check of such a host call goes through `Broker::authorize`, for any hop and any kind (`net`, `fs`, secrets, device actions).
  - **When the check needs the user,** the broker files the pending approval itself, the same card as for a declared capability (the local-network card included), and the host call stays pending until the user answers.
  - **On Allow** the request proceeds; **on Deny** it fails with `CapabilityDenied`.
  - **Declared capabilities** keep the upstream `beforeTool` park (card before the tool runs).
  - **`web_fetch`** becomes a plain extension: its manifest declares its URL, and it uses plain `fetch` with `redirect: "follow"`. Rust's egress already follows redirects per hop, so the redirect and local-network cards come from the core.
  - **Nested calls** lose the broker's "never park" rule, so a codemode script's nested call asks on its own card like any call.
- **Fully paused while waiting on the user (owner answer 2).** Suppose every live tool call waits on the user: parked on a card, blocked in the broker on a card, or awaiting nested calls that do. The adapter then reports the Harness idle, so the service stops.
  - **Clean suspend.** With no UI attached, Rust also closes the Harness cleanly, so a later kill does not count as a crash against `restartLimit`.
  - **Resume.** The next boot reopens it. Durable reruns the interrupted replay-safe calls, and their identical requests find the stored answer without a second card.
- **The spike comes first.** Task 1 checks that the VM works on native QuickJS before anything else is built.

**Tech Stack:**
- Pi Durable, pi-codemode, pi-ai, pi-schema and chord 1.7.0, pinned; 1.7.0 is the latest on npm (checked 2026-12-02);
- rquickjs 0.14.0 (quickjs-ng 0.16.2);
- Rust 1.97.0;
- Flutter 3.50.1 and frb 2.13.0.

**No new dependencies.** `@earendil-works/pi-codemode` is already installed as pi-durable's dependency (`pi-durable/package.json` L169). It becomes a direct pin at 1.7.0 so the bundle can import `/portable`.

**Spec:** [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md):
- §7.8: the sandbox runtime, the A/B table, the entry criteria and "Codemode defaults";
- §7.3: steps 1–7, "No per-extension enforcement";
- §7.7: the extension API;
- §7.1: wake and the awake cap;
- §6.3.

**Inputs:**
- the [Phase 2 overview](2026-11-28-pidroid-v2-phase2-overview.md) §2c;
- [2a Owner questions](2026-11-28-pidroid-v2-phase2a-extension-loader.md#owner-questions), item 5;
- the [2b plan](2026-12-01-pidroid-v2-phase2b-sandbox-tests.md) and the [2b rulings](2026-12-01-pidroid-v2-phase2b-rulings.md) "Notes for plan 2c";
- the [single-path approvals plan](2026-12-02-pidroid-v2-single-path-approvals.md) and its owner answers;
- the [UX batch rulings](2026-12-02-pidroid-v2-ux-batch-rulings.md);
- "Owner answers" below;
- `CLAUDE.md`.

## Upstream cross-check (2026-12-02)

**Versions.** Checked on npm on 2026-12-02 with `npm view <pkg> version`: pi-durable, pi-codemode, pi-ai and pi-coding-agent are all **1.7.0**, published 2026-11-27. That is exactly what `runtime-js/node_modules` holds, so there was no newer tarball to fetch.

**Upstream tests and examples** are not in the npm packages. They were read from the pi repository at `cf8c2dc` (main, 2026-12-02), using a sparse clone in the session scratchpad. pi-coding-agent 1.7.0 was unpacked with `npm pack`.

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Durable codemode tool | pi-durable 1.7.0 `dist/codemode/codemode.d.ts` L1–36 (header), L157–166 (`CodemodeToolOptions`); `codemode.js` L70–71 (`callers: ["model"]`, `replay: "safe"`), L211 (seed), L264 (`sandbox.start`), L409 (`checkFingerprint`), L642 (`executeTool(call.name, args, context, { key: \`c${call.id}\` })`); README L456–469 "Code Mode" | Durable needs one `CodemodeSandboxBase`. It journals each result before delivering it, reruns the script after a restart and reattaches nested calls by key. It refuses a replay when the fingerprint, `CODEMODE_MODULE_VERSION` (2) or the deadline changed, or when the script diverges. | Tasks 3, 9 |
| Nested calls and hooks | `dist/harness/types.d.ts` L290–330 (`executeTool`: "runs the `ToolTask` hooks (which see `call.parent`)"; "Awaiting a nested call holds this call's invocation … also while it is parked"), L1086–1092 (`ToolHookCall.parent`), L1099–1108 (`beforeTool` sleep parks the call) | A script's call is an ordinary nested tool task. The `beforeTool` gate parks it on `ApprovalSignal` for its declared capabilities, and the script's `await` waits. Only the broker's `nested → Required` rule stands in the way. | Task 4 |
| Replay policy after a restart | `types.d.ts` L351–352 (`replay?: "safe" \| "unsafe"`, "Default `unsafe`"); README L336 ("the tool reruns on reopen only when it is declared `replay: "safe"`; otherwise the model gets an `interrupted` error result"); L387 (nested calls follow their own policy); L426 ("A restart while the call is parked runs no tool code, also for a tool that is not replay-safe") | A call blocked in a host call when PiDroid dies is rerun from the start if it is replay-safe. If it is not, it ends `interrupted`. A parked call runs no code at a restart. | Tasks 4, 7 |
| Restart counting | `types.d.ts` L682–690 (`restartLimit`: "cut off by a crash, eviction, or reset (a close does not count) without changing its state"); `harness/scheduler.js` L262–264 (a task `running` at open gets `restarts + 1`), L2388–2393 (a committed new state resets the count), L389 ("A close is not a crash: a task it stopped is `pending` again, so the next open counts no restart for it"); PiDroid `RESTART_LIMIT` 10 (`harness-adapter.ts` L154) | A call held in an invocation (blocked on a card, or codemode awaiting a parked nested call) gains a restart for every kill. After 10 kills without an answer it would end `restart_limit`. A clean `close()` does not count, so PiDroid closes the Harness before it may be killed while waiting. | Task 7 |
| Tool parks | `types.d.ts` L203–213 (`ToolPark`), L226–234 (`ToolExecutionApi`: no tool name, no ambient context); README L392–430 "Tools that park"; CHANGELOG 1.6.0 | The upstream way for a tool to wait mid-run is to return a park and rerun from a checkpoint. That needs explicit tool code. It is compared with blocking in "Core asks vs. the tool park". | Task 4 |
| Call context | chord 1.7.0 `dist/context/index.d.ts` L9–14 (`Context` is passed explicitly: `abortSignal`, `telemetry`, `value()`), L31–35 (`withCancel(context)`: "an independently cancellable child context") | Upstream has no ambient call context. quickjs-ng 0.16.2 has no `AsyncContext` or `AsyncLocalStorage`, so the shim cannot find the call by itself. The standard `signal` init member is how a request names the call: the stamping wrapper gives each call its own `withCancel` child, whose signal is unique to it. | Task 5 |
| Wake and inspection | `types.d.ts` L787–796 (`Wake.active`: "some task can run now or is running"), L678–694 (`TaskRecordBase.owner`, `kind`), L797–836 (`TaskInspection` states), L932 `wake()`, L942 `inspect()`; README L368 | A held invocation counts as `active`. Upstream has no "waiting on the user" notion, so PiDroid derives one from `inspect()` and the broker's set of blocked calls. | Task 7 |
| Redirects | WHATWG Fetch, "HTTP-redirect fetch" step 12 (301/302 POST→GET, 303→GET, 307/308 keep method and body); PiDroid egress already follows this way, per hop, re-authorizing each (`egress/mod.rs` L31–38, L120, L139) | `redirect: "follow"` (the default) needs no extension code. Rust already authorizes every hop. What changes is that a hop needing the user now asks instead of being refused. | Task 4 |
| Remote protocol | pi-codemode 1.7.0 `dist/runtime/remote.d.ts` L1–40, L45–68, L91 (`serveCodemodeRemote`); `remote.js` L5–6 (flush at 1000 items or 1 MiB), L12–100; `protocol.d.ts` L12–36 (`VmStartData`), L48–92, L93–107 | Each execution is one `remote.execute(request, exchange)` call with plain-data messages. Upstream's serve side needs a quickjs-wasi module, so PiDroid ports it to Rust (2b rulings). | Task 2 |
| VM and deterministic mode | `dist/runtime/vm.js` L1–40, L44 (`DETERMINISTIC_VERSION = 1`), L56–65 (`prng`), L67–95 (WASI clock, `random_get`), L118 (`JOBS_PER_POLL = 50`), L132–140 (`timezoneOffset: 0`, `Intrinsics.ALL & ~WEAK_REF`), L214–256 (`bridge`), L258, L262–268 (fingerprint), L274; `inline.js` L3 (`DEFAULT_INTERRUPT_BUDGET = 100_000`); README L216–219, L314–343 | Native quickjs-ng seeds `Math.random` from `js__gettimeofday_us` (rquickjs-sys 0.14.0 `quickjs/quickjs.c` L2884) and takes local time from the process timezone (L49093–49135). PiDroid must build the clock, randomness and UTC in JS before the prelude freezes the built-ins. | Task 1 |
| rquickjs | rquickjs-core 0.14.0 `runtime/base.rs` L71, L124, L167, L208/L216; `context/builder.rs` L76–77; quickjs.c L556, L63275 | The synchronous `Runtime` gives vm.js's job-by-job drain with interrupt polls. A custom intrinsic tuple without `WeakRef` and `Performance` works. | Task 1 |
| Upstream conformance tests | pi repo `packages/codemode/test/deterministic.test.ts` L108–386 (L148: UTC, no `WeakRef`); `portable.test.ts` L60–130; `packages/durable/test/codemode.test.ts` L214, L261, L474, L822 | PiDroid ports these cases. | Tasks 1, 2, 9 |
| "Default way to chain" | pi-coding-agent 1.7.0 `dist/extensions/codemode/tool.js` L43–45; `docs/settings.md` L46 (`codemode.mode`, default `on`) | Durable's extension has no guideline, so PiDroid adds upstream's text as a section and keeps `on`. | Task 3 |
| Tool view | pi-coding-agent 1.7.0 `dist/extensions/codemode/renderer.js` L1–7; `CodemodeToolDetails` (`codemode.d.ts` L126–148), `NestedToolSlot` (`live.d.ts` L32–48); A2UI `ChildList` (`@a2ui/web_core` `src/types/common-types.d.ts` L944–954) | One codemode row lists the script's calls with their status. | Task 8 |
| Concurrency and limits | pi-coding-agent 1.7.0 `docs/codemode.md` "Limits" | Two workers, with 60 s admission. | Tasks 2, 10 |

**Version notes.** Nothing newer than 1.7.0 exists. pi-coding-agent 1.7.0's `docs/codemode.md` differs from the 1.6.1 copy PiDroid adapted only in the models link, `ImagesOptions` and a Bun note.

**What upstream has no equivalent for, so PiDroid builds it:**
- the native VM driver;
- the determinism layer;
- the Rust serve loop;
- the `CodemodeRemote` adapter;
- asking inside a host call (upstream has no capability model);
- the "waiting on the user" wake rule and the clean suspend (upstream reports a held invocation as active and counts kills against it).

## Core asks vs. the tool park (owner answer 4)

| | Core asks, host call waits (chosen for anything found while running) | Durable tool park (kept for declared capabilities) |
|---|---|---|
| Extension code | None: plain `fetch` and the VFS. | Returns a park and reruns from a checkpoint. |
| Card | Filed by the broker for the exact request, hop or local-network address. | Filed by the `beforeTool` gate for the declared requests. |
| While waiting | The call's invocation is held (a pending JS promise). It is reported as waiting on the user (Task 7). | No invocation is held; the slot is `sleeping`. |
| PiDroid stops (closed cleanly, or killed) | **Replay-safe tool:** reruns from the start (README L336). Its identical request finds the stored approval. An answered one needs no second card; a still-pending one waits on the same card. **Replay-unsafe tool (the default):** ends `interrupted` (README L336); the approval is cancelled with the task (Owner question 6). | Runs no tool code at a restart, also for replay-unsafe tools (README L426). |
| Kills while waiting | Each kill while `running` counts against `restartLimit` (`scheduler.js` L262–264). Task 7's clean close avoids it (L389). | Never counts. |

**Recommendation.**

- **The core asks for everything found while running:** redirect hops, local-network hops, any undeclared request.
- **The park stays where it is genuinely needed:**
  - for capabilities a tool **declares**: the card comes before any tool code runs, so it is safe for replay-unsafe tools and costs nothing while waiting;
  - for **codemode's nested calls**, which are ordinary calls going through the same `beforeTool` gate.
- **No extension parks for approvals.** The public `pidroid:approvals` helper is not built.

**How requests match after a rerun.**

- Approvals are keyed by `(task_id, request_json, attempt)`, with a deterministic id (`approval_id`, `broker/approvals.rs` L136; the lookup L232–239, the insert L304).
- A rerun of a replay-safe call keeps its Durable task id, and `request_json` is the normalized request:
  - for `net`: `{origin, method, url}`, without body or headers;
  - for `fs`: `{mount, op, path}`.
- So the rerun's identical request finds the newest approval of that task and request:
  - **answered allow:** its `once` lease covers the request (`Leases::OfCall(task)`);
  - **answered deny:** `CapabilityDenied` (`DenyReason::Answer`);
  - **pending:** the request waits on it again, with no second card.
- A rerun that asks for a different URL gets a new card. The docs tell authors to make the same request on a rerun.

**Non-network capabilities.** The same approach applies to every host call that `Broker::authorize` checks for a call. The callers are:
- egress (`net`, `secret:<name>:inject`, `model`; `egress/mod.rs` L776, L810, L824, L838);
- the generic `pidroid:*` host call (`agent.rs` L3024, device actions and the like);
- the VFS (`vfs/mod.rs` L301, L337; `vfs/ops.rs`; `vfs/shared.rs`; `vfs/watch.rs` L792).

The VFS checks synchronously inside its operations. So it returns `Ask(approval)` before any effect, and the async host-function layer waits for the answer and runs the operation once more. Hooks and background tasks name no call, so they keep failing with `CapabilityRequired` and an Inbox notice, as today.

## Audit: internal APIs the built-ins use (owner answer 1)

Every import or host call below is one an installed extension cannot reach. Extensions may import only the import map: the `virtual` packages and `pidroid:*` (`agent-docs/docs/extensions.md` L115).

| Built-in | Internal API (file:line) | What it is for | Resolution |
|---|---|---|---|
| `web-fetch` | `ApprovalSignal`, `bindCall`, `gateCall` (`src/approvals.ts` L17, L112, L161; imported `builtins/web-fetch/index.ts` L32) | its own per-hop gate, lease rebind, park | **Removed (Task 5):** the core asks per hop |
| `web-fetch` | `declareWebFetch`, `declareCapabilities("web_fetch", …)` (`approvals.ts` L89–95) | its declaration, in code | **Task 5:** `pidroid.capabilities` in `builtins/web-fetch/package.json`, read by the same `fillRequests` as installed extensions (`extensions.ts` L170–183) |
| `web-fetch` | `nested`, `api.callId.includes("/")` (the hop loop) | nested calls could not park | **Removed (Task 4)** |
| `web-fetch` | `redirect: "manual"` + `pidroidContext` (shim `globals.js` L1281–1301) | its own hop loop; naming the call | **Task 5:** `redirect: "follow"` and `signal: context.abortSignal`; `pidroidContext` is removed from the shim |
| `web-fetch` | `hostCall("html_text")` (`web-fetch/index.ts` L33) | HTML → text in Rust's converter process | **Task 5:** the public `pidroid:html` module (`toText`) |
| `device` (`share`, `notify`, `open_url`) | `declareCapabilities` in code (`builtins/device/index.ts` L19, L45–62); `notify` fills `conversationId`, which manifest templates cannot express | declarations | **Follow-up**, not 2c (Known gaps) |
| `request-grant` | `declareCapabilities("request_grant", …)` (`approvals.ts` L80–85) | asks ahead for any capability | **Core-only by design** |
| `approvals` | `gateCall`, `bindCall`, `declarationOf`, `hostCall("broker_task_ended")` (`builtins/approvals/index.ts` L11–12, L44) | the `beforeTool` gate | **Core-only by design** |
| `extension-install` | `callOf`, `declareCapabilities`, `fsRequest`, `hostCall("ext_propose")` (`builtins/extension-install/index.ts` L18–19, L95) | install proposals | **Core-only by design** (spec §7.3) |
| `stamp` | `ownerOf`, `stampDetails` (`builtins/stamp/index.ts` L9) | tool-view stamps | **Core-only by design** |
| `conversation-meta` | `hostCall("ui_conversations")` (L23, L190) | the conversation list | **Core-only by design** |
| `user-instructions` | `hostCall` (L9) | standing instructions | **Core-only by design** |
| `a2ui` (`render_ui`) | `ui-feed.ts` constants (`a2ui/index.ts` L21, `compile.ts` L12–13) | the UI pipeline | **Core-only by design** |
| `attachments`, `fs-tools` (`read`) | `image-processor.ts`, `image-budget.ts` (`attachments/index.ts` L25–26, `fs-tools/index.ts` L13) | image fitting | **Core-only for now** |
| `codemode` (new) | `hostCall("codemode_*")` (Task 2) | the VM | **Core-only by design** |
| `skills` (plan 2d Tasks 3 and 6) | `hostCall("skills_check")`, `hostCall("ui_skills")`, `hostCall("skill_propose")`, `declareCapabilities`/`fsRequest` (`builtins/skills/index.ts`; Rust answers only `ext: "skills"`, advisory) | which user skills the review record reports on; the index for Settings; `propose_skill` stages the draft in `/workspace/skill-drafts/<name>` (read under the call's `fs:/workspace:read` lease) for the Inbox, writing nothing | **Core-only by design** (plan 2d F15) |
| `skills` (plan 2d Task 3) | `VfsExecutionEnv`, `DEFAULT_CWD` (`vfs-env.ts`), `dist/skills.json` | discovery and the watch on `/files/skills`; the built-in skills' list | **Core-only by design** (plan 2d F15) |
| `skills` (plan 2d Tasks 1, 3) | `yaml` 2.9.1, bundled (not an import-map spec) | upstream's frontmatter parser (`frontmatter.js`) | **Core-only by design** (plan 2d F15) |
| `skills` (plan 2d Tasks 6, 7) | `declareCapabilities`/`fsRequest`, `hostCall("skill_propose")`; `hostCall("skills_extension_dirs")` | `propose_skill`; extension skill roots | **Core-only by design** (plan 2d F15; added by those tasks) |

"Core-only by design" is PiDroid's own machinery: the gate, install, UI and sandbox. Whether that exemption is acceptable is Owner question 5.

### The rule Rust applies today, and after this plan

**Today:**
- **No per-extension enforcement** (spec §7.3; OD-14). Rust does not match requests against the manifest. `broker_check` takes `{taskId, tool, requests, agentSays, nested}` and validates only the shape (`broker/approvals.rs` `CheckArgs`, L625–633). JS fills the manifest templates (`extensions.ts` `fillRequests`).
- **Declared capabilities** are asked at the `beforeTool` gate.
- **A capability not covered at a host call** is refused by `Broker::authorize` with `CapabilityRequired`. A live call gets no notice and no card (`broker/mod.rs` L146–171; extensions.md L298–308, step 7). A host call of no live call adds an Inbox notice.

**After this plan:**
- Per-extension enforcement is still absent (Owner question 7).
- A host call of a live call that needs the user asks on the card and waits.
- A host call of no call is unchanged: refused, with a notice.
- Rust stays the only boundary: no answer, no access, and every hop is re-checked and SSRF-filtered as today.

## Scope decisions (made while writing this plan)

- **Nested calls ask on the card.** This supersedes spec §7.3 step 7's codemode sentence, 1a ruling B1's `required` for nested asks, and the overview's "never park" line. A deny answer still holds for nested calls.
- **The core asks inside host calls; the park stays for declared capabilities** (see "Core asks vs. the tool park").
- **The manual-mode local-network machinery goes.** The in-memory `pin_hop` map and `authorize_local_hop` for `manual` fetches served only `web_fetch`'s own hop loop. A local-network hop is now pinned and asked inside egress's own follow loop, and the pin is stored on the approval as today (`policy/schema.rs` L77). `redirect: "manual"` stays standard: it returns the 3xx, and a fetch of its `Location` is an ordinary new request.
- **`models: true`** (owner, 2026-12-02; Task 5m, superseding `models: false`). Scripts get upstream's `models.*`; the catalog is the Harness's pi-ai `Models`, so it follows the providers `harness-adapter.ts` registers, with no codemode-side list.
- **`codemode.mode` stays "on"** (upstream's default). Every PiDroid model is a cloud model today.
- **The VM is not a `SandboxRuntime` job.** It reuses 2b's pieces (a capped allocator, a fresh engine per run, no host table) on rquickjs's synchronous `Runtime`.
- **The VM runs in a separate process (owner answer 9; Task 1b).** QuickJS polls for interrupts only at JS-level jumps and calls, so native work cannot be stopped from another thread (spike record P5; review I1). The pattern is the converter's:
  - `core/convert` never depends on pidroid-core (`convert/src/lib.rs` L5–10);
  - on desktop it is the child binary `pidroid-convert` (`pidroid-core/src/convert.rs` L6–9: stdin/stdout, killed at the deadline, `RLIMIT_AS`);
  - on Android it is `ConvertService`, `android:isolatedProcess="true"` in `:convert` (`AndroidManifest.xml` L76–80). It is bound per instance with `bindIsolatedService`, `BIND_NOT_PERCEPTIBLE`, and fed through pipes (`ConvertClient.kt` L46–60, L277–282). It is killed by unbinding plus its own watchdog (`ConvertService.kt` L30–40, L55–62, `WATCHDOG_MARGIN_MS` 1,000).

  Codemode differs in two ways:
  - **A long-lived duplex.** The pipes stay open for the whole script, with framed messages in both directions.
  - **No warm process.** Each script gets a fresh process, never reused, so one script can leave nothing for the next. No spare is kept warm: a spawn costs one process start per script, against model turns of seconds. A spare would hold memory between scripts and add idle and low-memory lifecycle code. Task 11 measures `codemode_spawn_ms`. A cold start over 500 ms on the emulator is recorded as a gap for the owner; nothing is added for it here.
- **No stored-format change.** The `approvals` table already has `task_id`, `tool`, `request_json`, `attempt`, `local_network` and `pinned_ip`. Codemode's journal lives in Durable's documents. So no version bump and no migration code.

## Global Constraints

- The Global Constraints of plans 1a through the single-path approvals plan still apply, among them:
  - exact pins;
  - build Rust from `core/`;
  - no real API keys in tests;
  - the runcloud CLI on API 36, never the MCP upload tools;
  - frb API without data enums or `u64`;
  - trusted UI rules;
  - commits by explicit path, never `git add -A`, only on `claude/fervent-cannon-lvas0s`;
  - `scripts/test.sh` before each commit.
- **Rust is the only security boundary.**
  - The VM's only native function is `bridge`.
  - The VM runs in a process with no host functions, no capability and (on Android) no permissions or app data. Its only channel is its two pipes. The core treats every frame from it as untrusted, checking its size and protocol, and kills it on any breach.
  - Every capability is decided by `Broker::gate` or `Broker::authorize`.
  - Secrets never enter JS.
  - The JS side only names the call. That is not a hard boundary until the Phase 4 process split, as noted at `globals.js` L1281–1286.
- **One approval path.** Every ask of a tool call (declared, mid-run, redirect hop, local network, nested) is the same in-chat card, stored in `approvals`. The notification, Inbox list, delivery at boot and cancel-on-end are unchanged. No Inbox notice is added for a live call.
- **Built-in tools are built like extensions.** A built-in **tool** extension imports only import-map specs and declares its capabilities in its `package.json`. The build checks this for `web-fetch` (Task 5); the "core-only by design" rows of the Audit are exempt.
- **No migration code** (CLAUDE.md). This plan changes no stored format and leaves no compatibility path for `pidroidContext` or the manual hop loop.
- **Upstream first.** Use the Durable codemode extension, `RemoteCodemodeSandbox`, the upstream prelude, `beforeTool` parks and chord `withCancel` unmodified, and cite them. A failed spike stops the plan (Task 1).

### Caps and values

| What | Value |
|---|---|
| VM heap (`CODEMODE_HEAP_BYTES`) | 64 MiB; a request may ask for less, never more |
| VM stack guard (`CODEMODE_STACK_BYTES`), thread stack | 1 MiB, on a 4 MiB VM thread in the child |
| Interrupt budget (`CODEMODE_INTERRUPT_BUDGET`) | `100_000`, fixed (it is in the fingerprint). It is a deterministic first line for JS-level loops, not a time bound (spike P5). |
| Compute time per run (`CODEMODE_COMPUTE_MS`) | `30_000` until Task 11 measures it. It counts only time the VM computes, from a start or a delivered result until the VM's next `idle`. Waits on tools or cards are excluded, so a script waiting days on a card is not cut off. It is summed over the run. Past it, the child is killed and the run fails `{ kind: "timeout", message: "Execution exceeded its compute time of <n> ms" }`. **Why 30 s:** the largest legitimate work is processing what tools return. That is bounded by the 16 MiB of call arguments per run and the prelude's 16 Mi-character output cap. Seconds of `JSON.parse`/`stringify` over that much is plausible on a phone. The interrupt budget alone stops a pure JS loop after about 2–3 s on desktop. |
| Child watchdog margin (`CODEMODE_WATCHDOG_MARGIN_MS`) | 1,000 ms, as `ConvertService.WATCHDOG_MARGIN_MS`. The child exits itself this long past its own count of the compute limit: a second line if the host's kill does not land. |
| Child memory (`CODEMODE_CHILD_MEMORY_BYTES`, desktop `RLIMIT_AS`) | 512 MiB, as the converter's `CHILD_MEMORY_BYTES`. On Android the low-memory killer bounds it (`BIND_NOT_PERCEPTIBLE`). |
| One frame on the pipes (`MAX_FRAME_BYTES`) | 19 MiB, both directions: `2 × (writes cap + message cap) + 1 MiB`, so a `done` at both VM caps fits even when JSON escaping doubles it (a const assert also checks `2 × codemode_reply cap + 1 MiB`). A larger frame from the child kills it (`kind: "sandbox"`). An output message the child would send over the cap (a single huge escaped `text()`) becomes the run's crash in the child instead. The core also re-checks every cap the child enforces (message, call arguments per run, store writes, output), that a call names a tool or global of the start and an image is PNG, JPEG, GIF or WebP, and bounds the crash text (1 MiB, which the child truncates to) and the fingerprint (1 KiB); a breach kills the child (`kind: "sandbox"`) and nothing past it is forwarded. |
| Re-run after an unexplained child death | once per run, while the run's recorded start and results total ≤ 32 MiB |
| Concurrent VMs (`MAX_CODEMODE_VMS`) | 2 processes. Admission waits up to 60 s, then fails (kind `sandbox`) with `No codemode worker became free within 60 s. Every worker is held by another script, often one waiting for the user to answer an approval card. Do not retry now: wait until the user has answered, or ask the user to answer the pending approvals. You can still call tools directly.` |
| Remote flush | 1,000 outputs or 1 MiB (`remote.js` L5–6) |
| One `codemode_reply` | 4 MiB JSON. Larger stops the run (`kind: "sandbox"`). |
| Pending approvals (`MAX_PENDING`) | 100, unchanged. A host call past it fails `CapabilityRequired`. |
| Wake recheck while active (`WAKE_RECHECK_MS`) | 15,000 ms |
| Clean suspend | at once when the run waits only on the user with no UI attached, after a fresh `wakeReport`, and before the service stops and the wakelock is released (Task 11 fix round 1, owner ruling; was 30,000 ms, `WAITING_SUSPEND_MS`). Every plan pass while the close runs keeps the last plan (fix round 2) |
| Fingerprint | `pidroid-native rquickjs 0.14.0, quickjs-ng <QJS_VERSION>, prelude <fnv1a8>, layer <fnv1a8>, deterministic 1, stack <bytes>, heap <bytes>, budget <n>` |

### Copy (exact)

| Where | Text |
|---|---|
| Prompt section `codemode_guideline` | `Use codemode to batch independent tool calls (Promise.allSettled), chain them, or filter large output, instead of many separate calls.` (pi-coding-agent 1.7.0 `tool.js` L44) |
| Tool view `codemode` | `displayName` `Run script`, `summary` `{details.callSummary}` (`"1 tool call"` / `"<n> tool calls"`) |
| `codemode.md` line 1 | `> Adapted from the pi-coding-agent 1.7.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).` |
| `codemode.md`, end of "Call tools" | `A call that needs the user's approval waits for it: the approval card appears in the chat under the codemode call, and the script's await resolves once the user answers. A denied call rejects with an Error whose message starts with CapabilityDenied. While a script waits for the user, PiDroid may stop in the background; the script resumes where it was once the user answers.` |
| Waiting host call ended without an answer | `CapabilityRequired: the call ended before the user answered` |
| `extensions.md` step 7 (replaces L308) | `7. Requests your tool makes while running need no approval code. Pass the call's signal to them (fetch(url, { signal: context.abortSignal })): a request PiDroid has not allowed then shows the user an approval card, including one per redirect, and waits for the answer. Allow lets it proceed; Deny makes it fail with CapabilityDenied. A request without the signal is not part of any call and fails with CapabilityRequired. If PiDroid stops while a request waits, a tool marked replay: "safe" runs again from the start and its identical request reuses the answer; other tools end interrupted. Declare what you know in advance in pidroid.capabilities: its card comes before your tool runs.` |

## Review Focus

1. **A script fans out calls that each need a card**, such as `Promise.allSettled` over 20 `web_fetch` calls to 20 sites. Expected:
   - one card per nested call, all under the one codemode row;
   - answering one runs only that call;
   - a call past `MAX_PENDING` rejects in the script with `CapabilityRequired`, and no Inbox notice is added.
   - Tests: Task 6 `fan_out_nested_calls_each_park`; Task 8 `nested_approvals_attach_to_codemode_row`.
2. **PiDroid stops while a request waits on a card,** and the user answers from the notification while it is stopped.
   - **Replay-safe tool:** the rerun's identical request proceeds with no second card, and the work done before the stop is not duplicated beyond what replay-safe allows. A codemode script does not run finished calls again.
   - **Replay-unsafe tool:** ends `interrupted`, its approval is cancelled, and the answer is not applied to anything else.
   - Tests: Task 4 `rerun_reuses_answer_given_while_stopped`, `unsafe_tool_interrupted_cancels_card`; Task 9 `kill_while_parked_replays_after_answer`; Task 11 `codemode_kill_replay`.
3. **A waiting host call is released on every exit:** Stop, the task ending, `fetch` aborted by its signal, the runtime closing. In each case the waiter ends, the card is cancelled (task end) or kept for the rerun (close), and no promise leaks.
   - Tests: Task 4 `waiter_released_on_stop_abort_and_close`.
4. **"Waiting on you" must not hide real work.** A generation, a running nested call, a compaction, a request in flight, or a sleep due within the grace window keeps the Harness active.
   - Tests: Task 7 `waiting_on_user_cases`.
5. **A replacement `web_fetch` is a real extension.** An installed copy with only plain `fetch` behaves exactly as the built-in: one card per hop, the cross-origin card, the local-network card (page or deny only), the redirect limit, the deny text.
   - Tests: Task 5 `extension_copy_of_web_fetch_matches_builtin`.
6. **Attribution cannot be borrowed or dropped silently.** A request with another call's signal names that call (accepted until Phase 4, as today). A request without a signal is refused with a notice. A signal derived with `AbortSignal.any` or `AbortSignal.timeout` combined with the call's still names the call.
   - Tests: Task 5 `fetch_signal_names_the_call`.
7. **A hostile script** reaches nothing but `tools`, and each limit ends it.
   - Native work (`JSON.stringify`, `indexOf` or `slice` in a loop; `new Array(2**32-1).join('')`; `reverse` or `copyWithin` on huge lengths) is ended by the compute limit.
   - Stop kills the child within 200 ms, mid-native-call.
   - A frame that breaks the protocol or the 19 MiB frame cap, or a message past a cap the child should enforce, kills the child.
   - The agent stays responsive throughout.
   - Tests: Task 1 `script_reaches_nothing_but_the_bridge`, `real_date_unreachable`; Task 1b `native_loops_end_at_compute_limit`, `stop_kills_child_mid_native_call`, `bad_frame_kills_child`; Task 9 `agent_stays_responsive_while_script_spins`.
8. **The child process dies without the core killing it** (the low-memory killer, a crash). The script re-runs once in a fresh child from its recorded start and results. It does not repeat any tool call or output already forwarded, and it completes. A second death fails the run with `kind: "sandbox"`. If the whole app dies, Durable's journal replays the script as before.
   - Tests: Task 1b `respawn_replays_without_repeating_calls`, `second_death_fails_sandbox`; Task 9 `kill_while_parked_replays_after_answer`.

---

## File structure

**`core/pidroid-core/src/`:**

| Path | Change |
|---|---|
| `runtime/codemode_vm.rs`, `runtime/codemode_layer.js` (Task 1) | moved to `core/codemode` in Task 1b |
| `codemode.rs` (new) | `CodemodeHost`, its `host_fns`, and `CodemodeProcess` (spawn, framed pipes, kill, compute clock, re-run) |
| `codemode/child.rs` (new) | `ChildSpawner` (desktop, the `pidroid-codemode` binary) |
| `jni/bridge.rs` | `AndroidCodemodeSpawner` over `HostBridge.codemodeSpawn` / `codemodeKill` |

**`core/codemode/` (new crate `pidroid-codemode`, Task 1b; never depends on pidroid-core):**
- `src/vm.rs` and `src/layer.js` (feature `vm`): the spike's VM, moved;
- `src/alloc.rs` (feature `vm`): the capped allocator, a copy of pidroid-core's `CappedAllocator` with a comment naming its twin;
- `src/wire.rs` (no rquickjs): `VmStart`, `VmMessage`, `VmReply`, the frames and the limits;
- `src/child.rs` (feature `vm`): `serve(input, output)`, the child's loop and watchdog;
- `src/bin/pidroid-codemode.rs`;
- `src/android.rs` (feature `jni`): `CodemodeNative.serve(inFd, outFd)`;
- `tests/vm.rs` (moved from `pidroid-core/tests/codemode_vm.rs`), `tests/child.rs`.

**Android (Task 1b):**
- `ui/android/app/src/main/java/app/pidroid/codemode/{CodemodeService,CodemodeClient,CodemodeNative}.kt`;
- `src/main/aidl/app/pidroid/codemode/ICodemode.aidl`;
- the `<service>` in `AndroidManifest.xml`;
- `HostBridge.kt`;
- `build.gradle.kts` and `scripts/build-android-libs.sh` (`libpidroid_codemode.so`).
| `broker/approvals.rs`, `broker/mod.rs` | no `nested`; `file_approval` shared by `gate` and the new `Broker::ask`; waiters; `waiting_tasks`; manual-mode `pin_hop` removed |
| `egress/mod.rs` | the follow loop asks per hop (local network included); manual mode returns the 3xx only |
| `vfs/{mod,ops,shared,watch}.rs` | `Ask` before any effect; retry after the answer |
| `agent.rs`, `app.rs`, `lib.rs`, `build.rs` | codemode host functions; waiting push to JS; the clean suspend; `PIDROID_CODEMODE_PRELUDE`; `AgentConfig.codemode_budget` (test-hooks) |
| `shims/globals.js` | the call is named by the request's signal; `pidroidContext` removed |
| `ui/api/types.rs`, the feed's parse, `frb_generated.rs` | `UiSlot.nested_task_ids` |
| `jni/debug.rs` | ops `codemodeProbe`, `debugCountValue` |

**runtime-js:**
- `package.json`; `build.mjs` (`dist/codemode-prelude.js`); `build-plugin.mjs` (`PIDROID_MODULES.html`; the import check for `web-fetch`);
- `src/pidroid/html.ts` (new); `src/pidroid/modules.d.ts`;
- `src/builtins/install.ts` (per-call `withCancel` child, signal binding, manifests for built-ins);
- `src/approvals.ts` (no `nested`, no `declareWebFetch`; signal lookup);
- `src/builtins/{approvals,web-fetch,codemode}/*`;
- `src/wake.ts` (new); `src/harness-adapter.ts`;
- `src/ui-feed.ts`; `src/ext-test.ts`; `src/conformance.ts`;
- `agent-docs/docs/{codemode,extensions}.md`; `agent-docs/examples/extensions/fetch-page/` (new).

**ui:** `lib/conversation/{overlay,tool_view,conversation_page}.dart`, `test/{overlay,tool_view}_test.dart`, `integration_test/app_test.dart`.

**Android, scripts, docs:** `SelfTest.kt`, `MockServer.kt`, `ui/android/README.md`, `scripts/emulator-selftest.sh`, `docs/testing/user-journeys.md`, the spec.

**Tests:**
- `core/pidroid-core/tests/{codemode,codemode_process,codemode_conformance,broker,approvals,web_fetch,egress,vfs,ext_web_fetch_copy}.rs`;
- `runtime-js/test/{ui-feed,wake,pidroid-modules,shim-fetch}.test.mjs`.

---

### Task 1: Spike: the upstream prelude on a native deterministic VM (decides A′ or B)

**Purpose.** Show that upstream's VM half runs on native QuickJS with upstream's deterministic semantics. If it does, A′ stands and this code is kept. If it does not, the plan stops here.

**Pass criteria (all must hold; record each in "Spike record"):**

- **P1. The prelude runs unmodified.** `PRELUDE_SOURCE` of pi-codemode 1.7.0, byte-identical with its FNV-1a hash recorded, evaluates on rquickjs 0.14.0 and runs scripts through `bridge` exactly as `vm.js` L214–284 does.
- **P2. Upstream's deterministic cases pass.** Every case of `deterministic.test.ts` L108–366 passes against `spawn_vm`, ported to Rust.
- **P3. Timezone independence.** The probe's output under `TZ=Asia/Tokyo` and `TZ=America/New_York` equals a plain rquickjs context's under `TZ=UTC`.
- **P4. Nothing is left un-virtualized.**
  - `WeakRef` and `FinalizationRegistry` are undefined.
  - `Date.now()`, `new Date()`, `performance.now()` and `Math.random()` follow the virtual clock and seed.
  - The real `Date` is unreachable through `Object.getPrototypeOf(new Date()).constructor`, `Reflect.construct(Date, [])`, `Date.prototype.constructor`, `new (Date.bind())()` and `Function("return Date")()`.
- **P5. Limits.**
  - `for(;;){}` and `while (true) await null` end at the budget, after the same number of polls on two runs.
  - A stop flag ends a computing VM within 50 ms.
  - A heap bomb fails with `InternalError: out of memory`.
  - Recursion 100,000 deep is a catchable `RangeError`.

**Fail paths:**
- If P1 fails, write the option-B plan: PiDroid's own prelude and `CodemodeSandboxBase` on the same VM.
- If P2–P4 cannot be met, write the plan for option A (upstream VM on a Wasm interpreter).
- Either way, stop, record and tell the owner.
- P5 failures are tuning, not a stop.

**Files:**
- Create: `core/pidroid-core/src/runtime/codemode_vm.rs`, `core/pidroid-core/src/runtime/codemode_layer.js`, `core/pidroid-core/tests/codemode_vm.rs`.
- Modify: `core/pidroid-core/src/runtime/{mod,quickjs}.rs`, `core/pidroid-core/build.rs`, `runtime-js/build.mjs`, `runtime-js/package.json`, this plan ("Spike record").

**Interfaces:**

- **Produces** (`crate::runtime::codemode_vm`, serde camelCase, byte-for-byte upstream's `protocol.d.ts` JSON):
  - `pub struct VmStart { code, tools: Vec<VmTool>, globals: Vec<VmGlobal>, memory_limit_bytes: Option<usize>, store: BTreeMap<String, String>, deterministic: Option<Deterministic> }`, with `VmTool { name, js_name, description }`, `VmGlobal { name, spread }` and `Deterministic { started_at: f64, seed: u32 }`.
  - `pub enum VmMessage { Call { id, target, name, args }, Output { item }, Done { ok, value, writes, error, during }, Crash { message }, Started { fingerprint }, Idle { seq, issued } }`, tagged by `type`.
  - `pub struct VmReply { id: u32, ok: bool, payload: Option<String>, seq: Option<u32>, now: Option<f64>, properties: Option<String> }`.
  - The rest of the VM API:
    - `pub struct VmLimits { interrupt_budget: u64, heap_bytes: usize, stack_bytes: usize }`;
    - `pub fn spawn_vm(start: VmStart, limits: VmLimits, post: Box<dyn FnMut(VmMessage) + Send>) -> Result<VmSession, String>`;
    - `VmSession::deliver(&self, VmReply)`, `VmSession::stop(&self)`, and `Drop` = `stop`;
    - `pub fn fingerprint(limits: &VmLimits) -> String`;
    - the constants of "Caps and values" and `PIDROID_DETERMINISTIC_VERSION = 1`.
- **Consumes:** `CappedAllocator` (`runtime/quickjs.rs`); `env!("PIDROID_CODEMODE_PRELUDE")`, copied by `build.rs` as it copies the bundle (L40–61).

- [ ] **Step 1: Write the failing tests** in `tests/codemode_vm.rs`.

  **The fixture.** A helper `run(code, opts) -> Recorded` mirrors upstream's `start()` (`deterministic.test.ts` L56–100): tools `echo` and `wait`; `startedAt = Date.UTC(2026, 0, 15, 10)`, seed 1; every call but `wait` is answered with its args as result `seq`, at `STARTED_AT + 1000 * seq`.

  **Ported cases:**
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
  - `layer_is_timezone_independent`: the test re-runs its own binary with `--exact probe_child` under each `TZ` and compares stdout. The probe prints the local-time constructors, getters, setters, `getTimezoneOffset`, the `to*String` family and `Date.parse` of offset-less strings.
  - `no_weakref_or_finalization_registry`;
  - `real_date_unreachable`;
  - `script_reaches_nothing_but_the_bridge`;
  - `spin_stops_at_budget_deterministically`;
  - `stop_ends_computing_vm_within_50ms`;
  - `heap_bomb_is_out_of_memory`;
  - `deep_recursion_is_range_error`;
  - `measure_polls_per_second` (`#[ignore]`).

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test codemode_vm`. Expected: FAIL (`codemode_vm` not found).

- [ ] **Step 3: Implement `spawn_vm` as a port of `vm.js` `startVm`.**
  - **Runtime.** A synchronous `rquickjs::Runtime::new_with_alloc(CappedAllocator{…})`, with `set_max_stack_size` and an interrupt handler that returns true on the stop flag or past the budget. The context is `Context::custom::<(Date, Eval, RegExpCompiler, RegExp, Json, Proxy, MapSet, TypedArrays, Promise, DOMException)>`.
  - **Determinism layer.** First evaluate `codemode_layer.js` `(startedAt, seed, readNow) => void`: the virtual `Date`, UTC mapping, `performance.now`, `Math.random` as upstream's `prng(seed ^ 0x9e3779b9)` (`vm.js` L56–65), and no path to the real constructor. `readNow` is a native closure over the run's clock, which never goes backwards.
  - **Then follow vm.js:** the prelude with `bridge`, `Started`, the script, `drain` with a stop poll every 50 jobs, `Idle`, results in `seq` order, and a budget trip as `Crash { message: "Execution exceeded its interrupt budget of <n>" }`.
  - **Prelude source.** `build.mjs` asserts pi-codemode is `1.7.0` and writes `PRELUDE_SOURCE` to `dist/codemode-prelude.js`.

- [ ] **Step 4: Run the tests.** Run `cd core && cargo test -p pidroid-core --test codemode_vm`, then the ignored measurement with `--nocapture`. Expected: PASS, and a polls/s figure.

- [ ] **Step 5: Record the spike.** Fill in "Spike record", then run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 6: Commit.** Run `git add core/pidroid-core/src/runtime/codemode_vm.rs core/pidroid-core/src/runtime/codemode_layer.js core/pidroid-core/src/runtime/mod.rs core/pidroid-core/src/runtime/quickjs.rs core/pidroid-core/build.rs core/pidroid-core/tests/codemode_vm.rs runtime-js/build.mjs runtime-js/package.json runtime-js/package-lock.json docs/superpowers/plans/2026-12-02-pidroid-v2-phase2c-codemode.md && git commit -m "feat(codemode): spike: upstream prelude on a native deterministic VM"`.

---

### Task 1b: Codemode VMs in a separate killable process (owner answer 9)

**Purpose.** QuickJS cannot be stopped during native work, and an in-process thread cannot be killed (spike record P5; `.superpowers/sdd/2026-12-02-pidroid-v2-phase2c-codemode/task-1-review.md` I1). So each script's VM runs in its own process, which the core kills outright. The spike's `codemode_vm` is kept unchanged as the VM core inside that process. A script only exchanges messages with the core, so no script capability changes.

**Files:**
- Create:
  - `core/codemode/{Cargo.toml,src/lib.rs,src/wire.rs,src/child.rs,src/alloc.rs,src/android.rs,src/bin/pidroid-codemode.rs,tests/child.rs}`;
  - `core/pidroid-core/src/codemode/child.rs` (with `codemode.rs` as the module root; the run logic is Task 2's);
  - `core/pidroid-core/tests/codemode_process.rs`;
  - `ui/android/app/src/main/java/app/pidroid/codemode/{CodemodeService,CodemodeClient,CodemodeNative}.kt`;
  - `ui/android/app/src/main/aidl/app/pidroid/codemode/ICodemode.aidl`.
- Move: `core/pidroid-core/src/runtime/codemode_vm.rs` → `core/codemode/src/vm.rs`; `runtime/codemode_layer.js` → `core/codemode/src/layer.js`; `core/pidroid-core/tests/codemode_vm.rs` → `core/codemode/tests/vm.rs`. Imports change and nothing else (`git mv`).
- Modify:
  - `core/Cargo.toml` (workspace member; the `pidroid-codemode` dev profile at opt-level 3, as the converter's);
  - `core/pidroid-core/{Cargo.toml,build.rs,src/lib.rs,src/runtime/mod.rs,src/jni/bridge.rs}`;
  - `ui/android/app/src/main/AndroidManifest.xml`;
  - `ui/android/app/src/main/java/app/pidroid/core/HostBridge.kt`;
  - `ui/android/app/build.gradle.kts`;
  - `scripts/build-android-libs.sh`;
  - `scripts/test.sh`.

**Interfaces:**
- **Consumes:** the Task 1 VM (`spawn_vm`, `VmSession`, `fingerprint`); the converter's pattern (Scope decisions).
- **Produces:**
  - **`pidroid_codemode::wire`** (no rquickjs; pidroid-core depends on the crate with `default-features = false`):
    - the Task 1 message types, moved here;
    - frames are a `u32` little-endian length followed by that much JSON, at most `MAX_FRAME_BYTES` (19 MiB, see the caps table);
    - host → child: `{"start": {start, limits, computeMs}}` once, then `{"reply": VmReply}`, or `{"stop": {}}`;
    - child → host: `{"msg": VmMessage}` and, last, `{"exited": {exhausted, polls}}`.
  - **`pidroid_codemode::child::serve(input: impl Read, output: impl Write) -> !`** (feature `vm`):
    - It reads `start` and runs `spawn_vm`, posting each `VmMessage` as a frame.
    - A reader thread delivers replies.
    - On `stop`, on EOF of the input, or on a bad frame, the reader thread calls `libc::_exit(0)` at once. The VM thread may be inside a C built-in, and `_exit` does not wait for it.
    - A watchdog thread counts compute time as the host does (from `start` or a reply until the VM's next `idle`). It `_exit`s at `computeMs + CODEMODE_WATCHDOG_MARGIN_MS`.
  - **Desktop.** The `pidroid-codemode` binary: `fn main() { serve(stdin, stdout) }`.
  - **Android.**
    - `libpidroid_codemode.so` (feature `jni`) exports `CodemodeNative.serve(inFd: Int, outFd: Int)`.
    - `CodemodeService` is `android:isolatedProcess="true"`, `android:process=":codemode"`, not exported, and loads only that library.
    - `ICodemode.open(in ParcelFileDescriptor input): ParcelFileDescriptor` returns the reliable output pipe and starts `serve` on a 4 MiB-stack thread.
    - `CodemodeClient.spawn()` binds with `bindIsolatedService(intent, BIND_AUTO_CREATE or BIND_NOT_PERCEPTIBLE, "codemode<n>", …)`. Each script gets a new instance name and so its own process. The name may use only letters, digits, `_` and `.` (`bindIsolatedService` rejects others), as the converter's `convert<n>`.
    - `CodemodeClient.kill(handle)` unbinds. An isolated process with no service left is killed by the system (AOSP `OomAdjuster`, as `ConvertClient.kt` L54–58 cites).
  - **The core's view.**

    ```rust
    pub trait CodemodeSpawner: Send + Sync {
        fn spawn(&self) -> Result<CodemodeChild, String>;
    }
    ```

    `CodemodeChild` holds the two pipe ends (a `File` each) and `kill()`.
    - `ChildSpawner` is desktop and tests: `std::process::Command` on the binary beside the current exe, as `ChildRunner::beside_current_exe` (`convert.rs`). It applies `RLIMIT_AS` = `CODEMODE_CHILD_MEMORY_BYTES` in `pre_exec`. `kill()` sends SIGKILL and waits.
    - `AndroidCodemodeSpawner` uses `HostBridge.codemodeSpawn(): IntArray [handle, readFd, writeFd]`, with the fds detached into Rust. `kill()` closes Rust's write end, so the child `_exit`s on EOF, then calls `HostBridge.codemodeKill(handle)` to unbind.
  - **`CodemodeProcess`** (`pidroid-core/src/codemode.rs`), one per run:
    - `start(start, limits)`, `deliver(reply)`, `stop()` (sends `stop`, then `kill()`), and a message stream.
    - The host's compute clock kills the child at `CODEMODE_COMPUTE_MS` and ends the run with the Caps-table timeout message.
    - A frame that is too large, unparsable or out of protocol kills the child, with `kind: "sandbox"`.
    - **Unexplained death.** A child that dies when the core did not kill it (EOF without `exited`) is replaced once:
      - the fresh child gets the same `start`, then the recorded replies in order;
      - each replayed message is compared with the one already forwarded, and is dropped if equal (deterministic mode);
      - a difference, a second death, or a record over 32 MiB fails the run with `kind: "sandbox"` and `the script's process stopped unexpectedly`.
  - **Build checks.**
    - `scripts/test.sh` checks that `libpidroid_core.so` does not contain the `pidroid_codemode::vm` or `child` symbols, and that `libpidroid_codemode.so` does not contain `pidroid_core` ones. This mirrors the converter's check.
    - `PIDROID_CODEMODE_PRELUDE` moves to the new crate's `build.rs`.

- [ ] **Step 1: Write the failing tests.**
  - `core/codemode/tests/child.rs` (the binary through `CARGO_BIN_EXE_pidroid-codemode`):
    - `child_runs_a_script_over_frames`;
    - `stop_frame_exits_mid_native_call` (`new Array(2**32-1).join('')` running);
    - `input_eof_exits`;
    - `bad_frame_exits`;
    - `watchdog_exits_past_compute_limit` (no host kill; `computeMs` 500).
  - `core/pidroid-core/tests/codemode_process.rs`:
    - `native_loops_end_at_compute_limit`: loops of `JSON.stringify`, `indexOf`, `slice`, plus `join`, `reverse` and `copyWithin` on huge lengths, at `CODEMODE_COMPUTE_MS` = 1,000. Each ends within 1.5 s with the timeout message, and no child is left (`/proc` scan by pid);
    - `compute_clock_excludes_waits` (a reply delayed 3 s with a 1 s limit: no kill);
    - `stop_kills_child_mid_native_call` (within 200 ms);
    - `bad_frame_kills_child` (a fake child sends a 20 MiB frame);
    - `caps_are_checked_again_in_the_core` (a fake child ignores each cap the child enforces);
    - `a_5_mib_store_save_finishes`;
    - `respawn_replays_without_repeating_calls` (SIGKILL the child after 2 calls; the host sees each call once, and the run completes);
    - `second_death_fails_sandbox`;
    - `rlimit_as_applied`;
    - `two_scripts_two_processes`.
  - The moved `core/codemode/tests/vm.rs` passes unchanged.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-codemode && cargo test -p pidroid-core --test codemode_process`. Expected: FAIL (crate missing).

- [ ] **Step 3: Implement the crate, the spawners and the Android service.** Move the files first with `git mv`, then add the wire, child and spawner code.

- [ ] **Step 4: Run the tests.** Run `cd core && cargo test -p pidroid-codemode && cargo test -p pidroid-core --test codemode_process`, then `scripts/test.sh`, then `scripts/build-android-libs.sh` (both libraries build). Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add core/Cargo.toml core/Cargo.lock core/codemode core/pidroid-core/Cargo.toml core/pidroid-core/build.rs core/pidroid-core/src/lib.rs core/pidroid-core/src/runtime core/pidroid-core/src/codemode.rs core/pidroid-core/src/codemode core/pidroid-core/src/jni/bridge.rs core/pidroid-core/tests/codemode_vm.rs core/pidroid-core/tests/codemode_process.rs ui/android/app/src/main/AndroidManifest.xml ui/android/app/src/main/java/app/pidroid/codemode ui/android/app/src/main/aidl/app/pidroid/codemode ui/android/app/src/main/java/app/pidroid/core/HostBridge.kt ui/android/app/build.gradle.kts scripts/build-android-libs.sh scripts/test.sh && git commit -m "feat(codemode): each script's VM in its own killable process"`.

---

### Task 2: The remote: Rust serve loop, host calls and the `CodemodeRemote` adapter

**Files:**
- Create: `core/pidroid-core/src/codemode.rs`, `core/pidroid-core/tests/codemode_conformance.rs`, `runtime-js/src/builtins/codemode/index.ts` (adapter part).
- Modify: `core/pidroid-core/src/{agent,lib}.rs`, `runtime-js/src/conformance.ts`.

**Interfaces:**
- **Consumes:** the wire types and `CodemodeProcess`/`CodemodeSpawner` (Task 1b).
- **Produces:**
  - **Rust.** `CodemodeHost::new(max_vms: usize, limits: VmLimits, compute_ms: u64, spawner: Arc<dyn CodemodeSpawner>) -> Arc<Self>` and `host_fns(self: &Arc<Self>) -> HostTable`:
    - `codemode_execute({ request })` → `{ run }`. It waits up to 60 s for a slot, caps the budget and heap as `serveCodemodeRemote` L13–21 does, and starts a `CodemodeProcess`.
    - `codemode_next({ run })` → `{ batch, messages } | { end: true }`, buffered as `remote.js` L56–95 does. A budget trip (`exited.exhausted`) or the compute limit becomes `{ type: "failure", error: { kind: "timeout", message } }`. A killed or failed child becomes `kind: "sandbox"`, as upstream's rejected RPC does (`remote.d.ts` L38–39).
    - `codemode_reply({ run, batch, reply })` → `{}`. A `stop` reply kills the child at once. Upstream stops a remote VM only at its next exchange (`remote.d.ts` L31–36); the kill is PiDroid's stricter version of that.
    - An unknown run or an unparsable reply stops the run with `failure` kind `sandbox`. The slot is released when the child has been reaped.
  - **JS.** `export const pidroidRemote: CodemodeRemote` and `export function createSandbox(): RemoteCodemodeSandbox`, which is `new RemoteCodemodeSandbox({ remote: () => pidroidRemote, memoryLimitBytes: CODEMODE_HEAP_BYTES })` from `@earendil-works/pi-codemode/portable`. `execute` loops on `codemode_next`. It starts each batch's `exchange` without awaiting it and replies when that settles (a rejection sends `stop`). It resolves on `end`.

- [ ] **Step 1: Write the failing tests.**
  - `tests/codemode_conformance.rs` runs `codemodeConformance()` from `conformance.ts`: upstream `deterministic.test.ts` L108–366 on the remote backend and `portable.test.ts` L60–130.
  - Rust unit tests in `codemode.rs`:
    - `output_flushes_at_1000_items`;
    - `third_execution_waits_for_a_slot`;
    - `admission_times_out_after_60s`;
    - `bad_reply_stops_run`;
    - `slot_released_when_child_reaped`;
    - `budget_trip_is_timeout_failure`;
    - `compute_limit_is_timeout_failure`;
    - `stop_reply_kills_child`;
    - `child_death_is_sandbox_failure` (after the one re-run).

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core codemode`. Expected: FAIL (`codemode_execute` unknown).

- [ ] **Step 3: Implement `CodemodeHost` and `pidroidRemote`.** Install `host_fns` in `agent.rs` next to the broker's. Use `ChildSpawner` on desktop, in tests and in the CLI, and `AndroidCodemodeSpawner` on Android, chosen where `agent.rs` chooses the `Converter`.

- [ ] **Step 4: Run the tests.** Run `cd core && cargo test -p pidroid-core codemode`, then `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/codemode.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/lib.rs core/pidroid-core/tests/codemode_conformance.rs runtime-js/src/builtins/codemode/index.ts runtime-js/src/conformance.ts && git commit -m "feat(codemode): RemoteCodemodeSandbox over a native Rust remote"`.

---

### Task 3: The codemode built-in: tool, prompt guideline, default on cloud models

**Files:**
- Create: `runtime-js/src/builtins/codemode/package.json`, `core/pidroid-core/tests/codemode.rs` (with fixtures `tests/fixtures/codemode_*.json`).
- Modify: `runtime-js/src/builtins/codemode/index.ts`, `runtime-js/src/harness-adapter.ts`.

**Interfaces:**
- **Consumes:** `createSandbox()`; `createCodemodeExtension` (`@earendil-works/pi-durable/codemode`); `installBuiltin`; `DebugTools` (`harness-adapter.ts` L1040).
- **Produces:**
  - `export const Codemode: Extension`: `createCodemodeExtension({ sandbox, models: false })` plus `section("codemode_guideline", () => GUIDELINE)`.
  - `export async function closeCodemode(): Promise<void>`, which is `sandbox.close()`.
  - The install: after `web-fetch`, before `Stamp`. `close` calls `closeCodemode()` before `h.close` (README L467).
  - `DebugTools.debug_count {}` (test-only, `replay: "unsafe"`): it appends a line to `/workspace/debug-count.txt` and returns the line count.

- [ ] **Step 1: Write the failing tests** in `tests/codemode.rs`:
  - `script_chains_tools`;
  - `prompt_has_codemode_section_and_guideline`;
  - `scripts_cannot_start_scripts`;
  - `output_spill_needs_no_card`;
  - `failed_script_keeps_partial_output`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test codemode`. Expected: FAIL.

- [ ] **Step 3: Implement the built-in and its install.** `package.json` has name `codemode`, version `1.0.0` and `toolViews: {}` until Task 8.

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/codemode runtime-js/src/harness-adapter.ts core/pidroid-core/tests/codemode.rs core/pidroid-core/tests/fixtures && git commit -m "feat(codemode): the codemode built-in, default for chaining tools"`.

---

### Task 4: The core asks inside a call's host calls; no `nested` rule

**Files:**
- Modify:
  - `core/pidroid-core/src/broker/{approvals,mod}.rs`;
  - `core/pidroid-core/src/egress/mod.rs`;
  - `core/pidroid-core/src/vfs/{mod,ops,shared,watch}.rs`;
  - `core/pidroid-core/src/agent.rs` (the generic `pidroid:*` host call at L3024; the waiting push);
  - `core/pidroid-core/src/ui/app.rs` (an answer wakes waiters);
  - `runtime-js/src/approvals.ts`, `runtime-js/src/builtins/approvals/index.ts`;
  - `core/pidroid-core/tests/{broker,approvals,egress,vfs}.rs`.

**Interfaces:**
- **Consumes:** the `approvals` table and `approval_id` (`broker/approvals.rs`); `hop_pin`; `deliver_answer` (`agent.rs` L3053).
- **Produces:**
  - **The gate.**
    - `Broker::gate(&self, task_id, tool, reqs, agent_says) -> Result<GateVerdict, PolicyError>`: `nested` is gone, and `Required` now means only the pending cap.
    - `CheckArgs` loses `nested`, and an unknown key is refused (`deny_unknown_fields`).
    - The gate's per-request planning and insert become `fn file_approval(tx, task_id, tool, req, pin, agent_says) -> Result<Filed, PolicyError>`, where `Filed` is `Runs | Denied(DenyReason) | Pending(ApprovalId) | Full`.
  - **Every tool call gets a lease token.** The `beforeTool` gate calls `broker_check` for every call, with `requests: []` for an undeclared tool, which returns `run` and a token. The broker records the tool name with the token. `afterTool` calls `broker_task_ended` for every call. JS keeps `leaseOf(taskId)` for Task 5.
  - **`Broker::ask`.** `async fn ask(&self, req: &CapabilityRequest, ext: Option<&str>, call: Option<&str>, pin: Option<HopPin>) -> Result<Authorized, CapabilityError>`:
    - It runs `authorize`. When that would refuse without a deny, and `call` names a live task, it runs `file_approval` for that task and the tool recorded with the token.
    - **`Pending(id)`:** it waits on the approval's waiter and then authorizes again, so the new `once` lease covers the request. The lease's `LEASE_MS` starts when the request proceeds.
    - **`Denied`:** `CapabilityDenied`.
    - **`Full`, or no live call:** `CapabilityRequired`, with a notice only when there is no call (unchanged).
    - The waiter ends with `CapabilityRequired: the call ended before the user answered` on `cancel_task` and on `release_waiters()` (runtime close). The future is dropped on `fetch_abort` (egress) or a VFS host call's abort; the approval stays pending for a rerun.
    - The new pending approval reaches the UI and the notification exactly as a gate's does.
  - **Answers wake waiters.** `Broker::answered(id)`, called where answers are stored, wakes its waiters. `deliver_answer` still sends `ApprovalSignal`. A blocked task has no park reading it, so it is harmless and marked delivered.
  - **Waiting tasks.** `Broker::waiting_tasks() -> Vec<String>`: the tasks with a host call waiting on a card. On every change, `agent.rs` calls the runtime's `waitingChanged(taskIds)` (`rt.call(MODULE, …)`, as `deliver_answer` does).
  - **Egress.**
    - In `follow` mode, each hop not covered by `covered_by` goes through `ask` (`net`, `secret:<name>:inject`, `model`).
    - A hop from another origin to an address in a blocked range is pinned inside the loop and asked with `local_network` and `pinned_ip` stored (the card offers page or deny only). It connects to exactly that address once answered `Allow(Once)`.
    - A same-origin hop inside a pinned device keeps the pin and follows the normal rules (owner ruling, 2026-12-02).
    - `manual` returns the 3xx and its absolute `Location`. The in-memory `pin_hop` map, `authorize_local_hop`'s manual path and the module doc's manual-mode paragraphs (`egress/mod.rs` L39–52) are removed.
  - **VFS.** `vfs.authorize` returns `VfsError::Ask(ApprovalId)` for a live call before any effect. The host-function layer waits through `Broker::ask` and runs the operation once more; a second `Ask` fails `CapabilityRequired`.
  - **Generic host calls** (`agent.rs` L3024) use `ask`.

- [ ] **Step 1: Write the failing tests.**
  - `tests/broker.rs`:
    - `nested_never_parks` becomes `nested_call_parks_like_any` (`Ask`, one pending approval, no notice); `nested_gate_honours_deny_once` is kept;
    - `ask_files_card_and_waits` (allow proceeds, deny fails `CapabilityDenied`, no notice);
    - `ask_without_call_refuses_with_notice`;
    - `ask_past_max_pending_is_required`;
    - `waiter_released_on_stop_abort_and_close`.
  - `tests/approvals.rs`:
    - `broker_check_invalid_and_nested` becomes `broker_check_refuses_nested_key`;
    - `undeclared_tool_call_gets_token_and_ends`;
    - `rerun_reuses_answer_given_while_stopped`. Fixture: a replay-safe extension tool fetches an undeclared URL, the agent is dropped while it waits, the user answers `Allow once` while stopped, and the agent restarts. The rerun's identical request proceeds without a second approval row, and the tool completes.
    - `rerun_waits_on_same_pending_card` (restart before answering: still one row, one card).
    - `unsafe_tool_interrupted_cancels_card` (a replay-unsafe tool, same scenario: `interrupted`, approval cancelled, the answer delivered `not_found`).
  - `tests/egress.rs`:
    - `follow_hop_asks_per_origin`;
    - `follow_hop_to_private_asks_local_network_card` (no site option; connects to the pinned IP);
    - `follow_same_origin_hop_in_pinned_device_normal_rules`;
    - `manual_returns_3xx_only`;
    - `follow_303_drops_body_307_keeps_it` (existing behaviour, now with an asked hop).
  - `tests/vfs.rs`: `fs_write_asks_then_writes`, `fs_ask_has_no_effect_before_answer`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test broker --test approvals --test egress --test vfs`. Expected: FAIL.

- [ ] **Step 3: Implement it.** Remove `nested` end to end; `web_fetch` passes nothing for it until Task 5 rewrites it.

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS. The existing `tests/web_fetch.rs` still passes: the manual loop still gates each hop through the beforeTool-era API until Task 5.

- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/broker core/pidroid-core/src/egress/mod.rs core/pidroid-core/src/vfs core/pidroid-core/src/agent.rs core/pidroid-core/src/ui/app.rs runtime-js/src/approvals.ts runtime-js/src/builtins/approvals/index.ts runtime-js/src/builtins/web-fetch/index.ts core/pidroid-core/tests/broker.rs core/pidroid-core/tests/approvals.rs core/pidroid-core/tests/egress.rs core/pidroid-core/tests/vfs.rs && git commit -m "feat(broker): a call's host calls ask on the card and wait; nested calls ask too"`.

---

### Task 5: Plain `fetch` names its call; `web_fetch` rebuilt as an ordinary extension

**Files:**
- Create: `runtime-js/src/pidroid/html.ts`, `core/pidroid-core/tests/ext_web_fetch_copy.rs`, `runtime-js/test/shim-fetch.test.mjs`.
- Modify:
  - `core/pidroid-core/src/shims/globals.js`;
  - `runtime-js/src/approvals.ts` (the lookup takes a signal; `declareWebFetch` deleted);
  - `runtime-js/src/builtins/install.ts`;
  - `runtime-js/src/builtins/web-fetch/{index.ts,package.json}`;
  - `runtime-js/build-plugin.mjs`, `runtime-js/src/pidroid/modules.d.ts`, `runtime-js/src/ext-test.ts`;
  - `runtime-js/agent-docs/docs/extensions.md`;
  - `core/pidroid-core/tests/web_fetch.rs`.

**Interfaces:**
- **Consumes:** Task 4 (`ask`, every call has a token, `leaseOf`); chord `withCancel` (`context/index.d.ts` L31–35).
- **Produces:**
  - **Per-call context.** `stampTool`'s wrapper runs `execute` with `withCancel(context).context`, binds that child's `abortSignal` to `leaseOf(api.taskId)`, and cancels the child when `execute` settles. Hooks and background tasks get no bound signal.
  - **The shim.** `fetch` names the call by the request's signal: `init.signal`, or a `Request`'s own. The lookup (`__pidroidSetCallLookup`) maps a signal to a token. `AbortSignal.any(signals)` and the shim's `Request` signal follow their sources: exactly one bound source names its call, and several different calls name none. `init.pidroidContext` is removed.
  - **`pidroid:html`.** `toText(html: Uint8Array, maxBytes: number): Promise<{ text: string; cut: boolean } | { error: string }>`, over `html_text`. Its mock resolves `{ text: "", cut: false }`.
  - **`web_fetch`.**
    - It imports only `@earendil-works/pi-durable`, `@earendil-works/pi-schema`, `@earendil-works/chord` types and `pidroid:html`.
    - It calls `fetch(url, { signal: context.abortSignal })`, with the default `redirect: "follow"`. It has no hop loop, gate, park, checkpoint or `nested` flag.
    - It keeps `replay: "safe"`. Output, details, limits and description are unchanged. `res.redirected` and `res.url` give the final URL its details already report.
    - Its `package.json` gains `"capabilities": { "web_fetch": [{ "kind": "net", "method": "GET", "url": "{args.url}" }] }`.
  - **Built-in manifests.** `installBuiltin` reads `pidroid.capabilities` from each built-in's `package.json` and declares them with `fillRequests`, the function installed extensions use.
  - **Build check.** `build-plugin.mjs` fails the build when `builtins/web-fetch/**` imports anything outside the import map.

- [ ] **Step 1: Write the failing tests.**
  - `shim-fetch.test.mjs`:
    - `fetch_signal_names_the_call`;
    - `any_of_call_and_timeout_names_the_call`;
    - `two_calls_signals_name_none`;
    - `no_signal_names_none`;
    - `pidroidContext_ignored`.
  - `tests/ext_web_fetch_copy.rs`:
    - **The copy.** It builds an extension draft at test time from `builtins/web-fetch/{index.ts,package.json}` with the tool renamed `web_fetch2` and the extension `web-fetch-copy`. The copy contains no approval code, and the test asserts its source has no `pidroid:` import but `pidroid:html`.
    - **The install.** The test proposes and installs it through the ordinary path (2a/2b).
    - **The comparison.** For each scenario it runs the same request against the built-in and against the copy, on the egress test servers of `tests/web_fetch.rs`. It asserts identical pending cards (capability, URL, `local_network`, `site_allowed`) and identical results apart from the tool name.
    - **The scenarios:**
      - a plain page (one card);
      - a same-origin redirect (a second card);
      - a cross-origin redirect (a card for the other origin, which gets no request before Allow);
      - a redirect to a private literal (local-network card, no site option);
      - a redirect loop (the egress redirect limit's error);
      - deny (`CapabilityDenied: Denied by the user`).
    - The test is named `extension_copy_of_web_fetch_matches_builtin`.
  - `web_fetch_imports_only_public` (node test over `build-plugin.mjs`).
  - `tests/web_fetch.rs` is updated where the hop loop's own text changed: the redirect-limit error is now egress's.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test ext_web_fetch_copy` and `cd runtime-js && npm test`. Expected: FAIL.

- [ ] **Step 3: Implement it.** Delete the hop loop, `ApprovalSignal`/`gateCall`/`bindCall` imports and `declareWebFetch`. `gateCall` and `bindCall` stay internal to the `approvals` built-in.

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/shims/globals.js runtime-js/src/approvals.ts runtime-js/src/builtins/install.ts runtime-js/src/builtins/web-fetch runtime-js/src/pidroid/html.ts runtime-js/src/pidroid/modules.d.ts runtime-js/build-plugin.mjs runtime-js/src/ext-test.ts runtime-js/test/shim-fetch.test.mjs runtime-js/agent-docs/docs/extensions.md core/pidroid-core/tests/ext_web_fetch_copy.rs core/pidroid-core/tests/web_fetch.rs && git commit -m "feat(ext): plain fetch names its call; web_fetch is an ordinary extension"`.

---

### Task 6: Codemode's nested calls on the card

**Files:**
- Modify: `runtime-js/src/ui-feed.ts` (`isParked`), `runtime-js/test/ui-feed.test.mjs`, `core/pidroid-core/tests/codemode.rs`.

**Interfaces:**
- **Consumes:** Tasks 4–5; `LiveState.nestedTools`; the waiting task set (`waitingChanged`).
- **Produces:** `isParked(live, waiting)` adds two cases:
  - a `running` tool slot whose task is in `waiting` (blocked on a card) counts as parked;
  - a `running` tool slot counts as parked when all its unfinished nested descendants (following `parentTaskId`) are `sleeping`, `waiting`, or in `waiting`.

- [ ] **Step 1: Write the failing tests.**
  - `tests/codemode.rs`:
    - `nested_call_parks_on_card_then_runs`;
    - `nested_deny_rejects_in_script`;
    - `fan_out_nested_calls_each_park`;
    - `nested_redirect_hop_asks_under_codemode_row` (a nested `web_fetch` whose redirect blocks on a card);
    - `nested_call_adds_no_notice`.
  - `ui-feed.test.mjs`:
    - `isParked_running_slot_with_sleeping_nested`;
    - `isParked_running_slot_blocked_on_card`;
    - `isParked_false_while_a_nested_call_runs`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test codemode`. Expected: FAIL.

- [ ] **Step 3: Implement the `isParked` cases.**

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add runtime-js/src/ui-feed.ts runtime-js/test/ui-feed.test.mjs core/pidroid-core/tests/codemode.rs && git commit -m "feat(codemode): nested calls ask on the in-chat card"`.

---

### Task 7: Waiting on the user counts as idle, with a clean suspend (owner answer 2)

**Files:**
- Create: `runtime-js/src/wake.ts`, `runtime-js/test/wake.test.mjs`.
- Modify: `runtime-js/src/harness-adapter.ts`, `core/pidroid-core/src/app.rs`, `core/pidroid-core/src/agent.rs`, `core/pidroid-core/tests/codemode.rs`, `core/pidroid-core/tests/approvals.rs`.

**Interfaces:**
- **Consumes:**
  - `Harness.inspect()` and `Wake`;
  - `waitingChanged` (Task 4);
  - `GRACE_MS` (`harness-adapter.ts` L157);
  - `App::set_ui_visible` (`app.rs` L449);
  - the awake cap (`app.rs` L41–60);
  - Durable's clean close (`scheduler.js` L389).
- **Produces:**
  - **`isWaitingOnUser(inspection, blocked: ReadonlySet<string>, now: number): boolean`**, true exactly when all of these hold:
    - at least one live task exists, and none is `pending`;
    - every `sleeping` task has no `until` or has one more than `GRACE_MS` away;
    - every `running` task is either a `pi.tool` task in `blocked`, or a `pi.tool` task with at least one live descendant (by `record.owner`) all of whose live descendants qualify, recursively.

    Any other running task (a generation, a compaction, a hook task, a tool whose request is in flight) makes it false.
  - **`reportedWake(wake, waiting): Wake`** is `waiting ? { active: false, at: wake.at } : wake`.
  - **The adapter** reports `reportedWake` to Rust (`wake_changed`) as `{ active, at, waitingOnUser }`. It re-evaluates on every `onWake`, on `waitingChanged`, and every `WAKE_RECHECK_MS` while the Harness is active. `harnessParked` and `nextPark` keep reading the Harness's own `wake`.
  - **The service and the awake cap.** Rust's plan follows `wake_changed` (`waker.rs` `plan`): the service stops and the wakelock is released. A waiting run no longer runs the awake-cap window, so it never gets `AwakePaused`.
  - **Clean suspend.** When `waitingOnUser` has held for `WAITING_SUSPEND_MS` with no UI attached (Task 11 fix round 1: at once, no window, and before the plan stops the service), `App` closes the agent the clean way (`Agent` close: `closeCodemode`, then `h.close`, then the runtime). That ends no waiting task: they become `pending` again with no restart counted. Approvals stay pending; waiters are released by `release_waiters`.
    - **Exception.** No suspend while a replay-unsafe tool is in `blocked`: a close would end it `interrupted`. Owner question 6 covers what happens if Android stops PiDroid anyway.
    - **Reopening.** The next `App::wake` reopens it: an answer from the notification or the Inbox, `app_opened`, an alarm, or new input. Durable reruns the replay-safe calls, whose requests match the stored answers (Task 4).

- [ ] **Step 1: Write the failing tests.**
  - `wake.test.mjs` `waiting_on_user_cases`:
    - codemode running with a nested sleeping call → true;
    - the nested call running → false;
    - a tool in `blocked` → true;
    - a generation beside a parked call → false;
    - a pending task → false;
    - a sleep due in 60 s → false;
    - a tool waiting on a sleeping nested task → true;
    - no tasks → false.
  - `tests/codemode.rs` (test-hooks, `RecordingPlatform`, `waker.rs` L109–125):
    - `codemode_waiting_on_card_reports_idle`: within 20 s of the nested card, the last `WakePlan` has `service: false` and no `AwakePaused` notice is added. After `Allow once` the plan is active again until the script completes.
    - `waiting_idle_then_killed_resumes_after_answer`: once idle, drop the agent, answer while stopped, and restart. The script completes, and `debug_count` ran once.
    - `waiting_survives_more_kills_than_restart_limit`: with no UI, suspend, then kill and boot 12 times without answering. Then answer. The script completes, and no `restart_limit` result is produced.
  - `tests/approvals.rs`:
    - `blocked_fetch_reports_idle_and_suspends` (a replay-safe extension's undeclared fetch);
    - `unsafe_blocked_call_never_suspended`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test` and `cd core && cargo test -p pidroid-core --features test-hooks --test codemode --test approvals`. Expected: FAIL.

- [ ] **Step 3: Implement `wake.ts`, the adapter hooks and `App`'s suspend.**

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add runtime-js/src/wake.ts runtime-js/test/wake.test.mjs runtime-js/src/harness-adapter.ts core/pidroid-core/src/app.rs core/pidroid-core/src/agent.rs core/pidroid-core/tests/codemode.rs core/pidroid-core/tests/approvals.rs && git commit -m "feat(wake): a run waiting only on the user lets PiDroid stop and resume"`.

---

### Task 8: The codemode tool view and nested approvals in the chat

**Files:**
- Modify:
  - `runtime-js/src/ui-feed.ts` (`shapeLive`, `shapeEntry`);
  - `runtime-js/src/builtins/codemode/package.json`;
  - `core/pidroid-core/src/ui/api/types.rs` and the feed's parse;
  - the frb files;
  - `ui/lib/conversation/{overlay,tool_view,conversation_page}.dart`;
  - `ui/test/{overlay,tool_view}_test.dart`;
  - `core/pidroid-core/tests/tool_views.rs`.

**Interfaces:**
- **Produces:**
  - **Feed slots.** `FeedSlot.nestedTaskIds: string[]` holds every unfinished descendant's task id, and `UiSlot.nested_task_ids: Vec<String>` carries it. A codemode slot without details gets `details = { calls: [{ name, args (compact JSON ≤ 200 chars), status }], callSummary }` from its nested slots. `shapeEntry` adds `callSummary` to a done codemode result.
  - **The view.** `toolViews.codemode`:

    ```json
    { "displayName": "Run script", "icon": "code", "summary": "{details.callSummary}",
      "components": [
        { "id": "root", "component": "List", "children": { "componentId": "call", "path": "/details/calls" } },
        { "id": "call", "component": "Row", "children": ["name", "status"] },
        { "id": "name", "component": "Text", "text": { "@path": "name" } },
        { "id": "status", "component": "Text", "text": { "@path": "status" } } ] }
    ```

  - **The icon.** `toolViewIcon('code')` is `Icons.code`.
  - **Overlay.** `ChatRow.approvals: List<UiApproval>` replaces `approval`. A pending approval whose `taskId` is the slot's or in its `nestedTaskIds` attaches to that row, in task order. This covers both declared cards and cards filed by a blocked host call.

- [ ] **Step 1: Write the failing tests:**
  - `nested_approvals_attach_to_codemode_row`;
  - `blocked_call_card_attaches_to_its_row`;
  - `codemode_view_lists_calls`;
  - `builtin_codemode_view_valid`;
  - `codemode_slot_details_synthesized_from_nested`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/overlay_test.dart test/tool_view_test.dart` and `cd runtime-js && npm test`. Expected: FAIL.

- [ ] **Step 3: Implement it.** Regenerate frb per the 1c rulings.

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add runtime-js/src/ui-feed.ts runtime-js/test/ui-feed.test.mjs runtime-js/src/builtins/codemode/package.json core/pidroid-core/src/ui core/pidroid-core/src/frb_generated.rs ui/lib/conversation ui/lib/src/rust ui/test/overlay_test.dart ui/test/tool_view_test.dart core/pidroid-core/tests/tool_views.rs && git commit -m "feat(ui): codemode tool view; nested approvals under the codemode row"`.

---

### Task 9: Entry criterion on the desktop: replay after a kill, responsive agent

**Files:**
- Modify: `core/pidroid-core/tests/codemode.rs`, `core/pidroid-core/src/agent.rs` (`AgentConfig.codemode_budget`, test-hooks only).

**Interfaces:**
- **Consumes:** `restart` and `start` (the `tests/approvals.rs` pattern); `debug_count`; Tasks 6–7.

- [ ] **Step 1: Write the failing tests.**
  - `kill_while_parked_replays_after_answer`.
    - The script: `const n = await tools.debug_count({}); await tools.write({path:"/files/r.md", content: String(n)}); return [n, Math.random(), Date.now()]`.
    - Kill while `write` is parked, answer `Allow once` while stopped, then restart.
    - Expected: `Script completed`, the count file has 1 line, and `/files/r.md` is `1`.
  - `kill_mid_call_does_not_rerun_finished_calls`.
  - `replay_keeps_clock_and_randomness`.
  - `stop_while_nested_parked_ends_vm_and_card`: the approval is cancelled, no `pidroid-codemode` child process is left after 1 s, and no notice is added.
  - `agent_stays_responsive_while_script_spins`: run once with `for(;;){}` and once with a native loop (`for(;;) s.indexOf("x")` over a 4 MiB string). B's turn settles meanwhile, and 20 `App::status()` calls each return within 200 ms. The native loop ends at the compute limit.
  - `app_killed_while_child_runs_replays`: drop the agent (main side) while the child computes. The child exits on EOF. After the restart the script replays from the journal in a fresh child and completes.
  - `fingerprint_change_refuses_resume`: restart with another `codemode_budget`. Expect `The script cannot resume: the sandbox changed since it started` (upstream `codemode.test.ts` L822).

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test codemode`. Expected: FAIL (`codemode_budget` unknown).

- [ ] **Step 3: Implement the test hook.** Fix any defect a test shows in its owning file, in this commit.

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/agent.rs core/pidroid-core/tests/codemode.rs && git commit -m "test(codemode): replay after a kill, responsive agent (desktop entry criterion)"`.

---

### Task 10: Agent docs and spec text

**Files:**
- Modify: `runtime-js/agent-docs/docs/codemode.md`, `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`, the agent-docs test in `runtime-js/test/`.

- [ ] **Step 1: Write the failing test.** `codemode_doc_matches_pidroid`. The doc has no `Phase 2` and keeps upstream's `## Models` section (Task 5m: `models: true`). It contains the Copy paragraph, `64 MiB` and `At most two codemode scripts run at once`, and its first line is the 1.7.0 attribution.

- [ ] **Step 2: Run it and confirm it fails.** Run `cd runtime-js && npm test`. Expected: FAIL.

- [ ] **Step 3: Edit the doc and the spec.**

  **Doc.**
  - Remove the Phase 2 note and the `codemode.mode` paragraph. Keep upstream's Models section and Task 5m's PiDroid paragraph.
  - Add the Copy paragraph.
  - Limits:
    - `A script's VM has 64 MiB of memory.`;
    - `At most two codemode scripts run at once. At capacity, a new script waits for a free one in arrival order; one that gets none within 60 seconds fails without running.`;
    - `A script runs in its own process. Time spent computing (not waiting for tools or for the user) is limited to <CODEMODE_COMPUTE_MS / 1000> seconds per script; past it the script is stopped and fails with a timeout.`;
    - keep the last two upstream bullets;
    - `Scripts run in UTC: Date shows UTC whatever the phone's time zone.`

  **Spec.**
  - §7.3 step 7 becomes: `A capability a tool call needs while running is asked by the core: the host call files the approval card itself (per redirect hop, the local-network card included) and waits for the answer; Allow proceeds, Deny fails with CapabilityDenied. A host call of no tool call (hooks, background tasks) fails with CapabilityRequired and a notice. Nested calls, codemode's included, go through steps 1–5 like any call (owner, 2026-12-02).`
  - §7.7: requests name their call by the standard `signal`; `pidroid:html` is listed; `pidroidContext` is gone.
  - §7.8 adds: `Chosen in plan 2c: A′, the upstream RemoteCodemodeSandbox and prelude on a native QuickJS VM, each script in its own killable process (Android: an isolatedProcess service, as the converter; owner, 2026-12-02), with a compute-time limit (spike record in the 2c plan).`
  - §7.1 adds: `A run whose live tool calls all wait on the user counts as idle; with no UI attached the Harness is closed cleanly so waiting counts no restarts (plan 2c Task 7).`

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add runtime-js/agent-docs/docs/codemode.md runtime-js/test docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "docs(codemode): PiDroid's codemode page; spec follows plan 2c"`.

---

### Task 11: Emulator journeys and the entry criterion record

**Files:**
- Modify:
  - `ui/android/app/src/debug/java/app/pidroid/debug/{SelfTest,MockServer}.kt`;
  - `core/pidroid-core/src/jni/debug.rs`;
  - `core/codemode/src/wire.rs` (`CODEMODE_COMPUTE_MS`);
  - `ui/integration_test/app_test.dart`;
  - `scripts/emulator-selftest.sh`;
  - `docs/testing/user-journeys.md`;
  - `ui/android/README.md`;
  - `runtime-js/agent-docs/examples/extensions/fetch-page/` (new);
  - this plan.

**Interfaces:**
- **Consumes:** everything above; `kill_resume_via_alarm`'s pending-state pattern (`SelfTest.kt` L617–700).
- **Produces:**
  - **Debug ops.** `debugCountValue` returns the count. `codemodeProbe` logs:
    - `codemode_spawn_ms`: cold spawn to `started`, median of 10;
    - `codemode_roundtrip_ms`: 50 `echo` calls over the pipes;
    - `codemode_reference_ms`: the reference workload, a script that `JSON.parse`s, filters and `JSON.stringify`s 16 MiB of tool output (the per-run argument cap). Its compute time is read from the host's clock.
    - `codemode_stop_ms`: from Stop during `new Array(2**32-1).join('')` until the isolated process is gone.
  - **MockServer markers.** `CODEMODE_KILL_MARKER` gives Task 9's kill script. `CODEMODE_SPIN_MARKER` gives a native loop (`for(;;) s.indexOf("x")`).
  - **`codemode_child_isolated`** (suite `core`). The child's process runs under an isolated UID, as in the converter's self-test. It has no network, and opening the app's data dir fails.
  - **`codemode_kill_replay`** (suite `lifecycle`).
    - Submit the kill marker and wait for the pending approval, with the UI detached.
    - Wait until `AgentService.running` is false, the wakelock is released and the agent is suspended, within 60 s (owner answer 2).
    - Kill the process, restart it, and answer `Allow once` with the debug `answer` op.
    - **Pass:** `Script completed`, `debugCountValue == 1`, and the answer within 90 s of the restart.
  - **`codemode_spin_responsive`** (suite `core`). **Pass:** each of 20 `Native.status()` calls takes under 250 ms, and the native spin ends at the compute limit plus 2 s. `codemode_stop_ms` is under 500.
  - **Journeys:**
    - J24, "A codemode script asks on the card" (`ui:codemode_card_in_chat`).
    - J25, "A script waiting on you lets PiDroid stop, then resumes" (`lifecycle` `codemode_kill_replay`).
    - J26, "An extension's plain fetch asks on the card" (`ui:extension_fetch_card`). The shipped example `fetch-page`, a copy of `web_fetch` with no approval code, is proposed and installed. Its first request and its redirect each show a card.
  - **README:** Pixel checklist item 37 (`core` and `lifecycle`; read both codemode figures).

- [ ] **Step 1: Write the failing tests:** the self-tests, the J24 and J26 integration tests, and `codemode_ops_parse`.

- [ ] **Step 2: Run them and confirm they fail.** Run `scripts/emulator-selftest.sh core`. Expected: FAIL (`unknown op "codemodeProbe"`).

- [ ] **Step 3: Implement it and measure.**
  - Set `CODEMODE_COMPUTE_MS` to the larger of 10,000 and 5 × the emulator's `codemode_reference_ms`, rounded up to 5,000s. Five times covers a phone slower than the emulator and a script that does the reference work more than once.
  - `CODEMODE_INTERRUPT_BUDGET` stays 100,000: it is no longer the time bound.
  - Record `codemode_spawn_ms`. Over 500 ms goes to "Known gaps" for the owner; no warm process is added in this plan.
  - Add J24–J26 and their coverage rows.

- [ ] **Step 4: Verify.** Run `scripts/emulator-selftest.sh core`, `lifecycle` and `ui` (run.cloud, API 36, runcloud CLI). Expected: `failed=0` each. Fill in both records, then run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt core/pidroid-core/src/jni/debug.rs core/codemode/src/wire.rs ui/integration_test/app_test.dart scripts/emulator-selftest.sh docs/testing/user-journeys.md ui/android/README.md runtime-js/agent-docs/examples/extensions/fetch-page docs/superpowers/plans/2026-12-02-pidroid-v2-phase2c-codemode.md && git commit -m "test(android): codemode and extension-fetch journeys; Phase 2 codemode entry criterion"`.

---

## Spike record

Recorded 2026-12-02 on the desktop (x86_64 container, dev profile with QuickJS at opt-level 3). Tests: `core/pidroid-core/tests/codemode_vm.rs`, 29 passed (after fix round 1), `measure_polls_per_second` ignored and run by hand.

| Criterion | Result | Notes |
|---|---|---|
| P1 prelude unmodified (hash) | **Pass** | `build.mjs` checks pi-codemode is 1.7.0 and writes `PRELUDE_SOURCE`, read by path from `dist/runtime/prelude-source.js`, to `dist/codemode-prelude.js`. The file equals the import, 17,344 UTF-16 units. Its FNV-1a is **`4dce1bde`**, which equals upstream's `PRELUDE_HASH` (`vm.js` L46–54). `build.rs` embeds the file unchanged. `codemode_vm.rs` evaluates it as `codemode-prelude.js` with `bridge` ported from `vm.js` L214–256, then runs it as L258–286 do. The port is `run`, `drain` with a poll every 50 jobs, `stalled`, and `started`/`idle`. Tests: `prelude_is_upstream_1_7_0_unmodified`, `messages_are_upstreams_protocol_json`, plus every case below. |
| P2 upstream deterministic cases | **Pass** (VM half) | All 14 `it`s of L108–364 are ported, one test each. 12 are named in the brief; L148 is in `no_weakref_or_finalization_registry`, and L343 is `finished_once_it_has_its_outcome`. Upstream's pinned random values match exactly: seed 1 gives `0.34227450605335275`, seed 0 gives `[0.6711372530266764, 0.7258461452833667]`. So do the clock values (`[STARTED_AT, 0]`, then `[STARTED_AT + 1000, 1000]`), the ISO string, the idles, `during`, the call numbering, the properties and the script names. Some assertions belong to the host, not the VM: `execution.js` `deliver()` L186–200 ("not a finite number", "used once", "not waiting", "not an object"), `start()` L455–462 ("script names must be unique"), `run.finished`, `result.calls` and abort's `kind: "aborted"`. They live in `CodemodeSandboxBase`, which A′ runs unmodified, and Task 2's conformance runs them through the remote. For each of those, the Rust test checks what the VM does with that input. |
| P3 timezone independence | **Pass** | `layer_is_timezone_independent` reruns the test binary with `--exact probe_child`. The probe prints 937 lines: 20 instants × getters, `getTimezoneOffset` and the `to*String` family (US DST transition hours included), 25 local-field constructors, 25 setters × 6 bases, and 78 `Date.parse`/`new Date(string)` strings with and without an offset. Under `TZ=Asia/Tokyo`, `America/New_York`, `Asia/Kolkata` and `UTC`, the layer's output equals a plain `Context::full` under `TZ=UTC` line for line. Without the layer, the plain context's output differs under Tokyo and under New York. Under Kolkata, execute (non-deterministic) mode gives `[5,-330,"function","function"]`, as upstream L156 expects. |
| P4 nothing un-virtualized | **Pass** | `WeakRef` and `FinalizationRegistry` are undefined (`no_weakref_or_finalization_registry`). `clock_and_random_follow_the_run` covers `Date.now()`, `new Date()`, `Date()`, `performance.now()`, `performance.timeOrigin` and `Math.random()`, with the clock rounded as upstream's WASI clock. `real_date_unreachable` checks that the real `Date` is unreachable through `Object.getPrototypeOf(new Date()).constructor`, `Date.prototype.constructor`, `Reflect.construct(Date, [])`, `Reflect.construct(Date, [], f)`, `new (Date.bind())()`, `Function("return Date")()`, indirect `eval`, a subclass and `globalThis.Date`, and that the frozen `Date` cannot be replaced. `script_reaches_nothing_but_the_bridge` checks that the globals are only ES built-ins, `atob`/`btoa`, `queueMicrotask`, `performance` and the prelude's own, and that `bridge`/`readNow` are unreachable. It also checks that `Atomics` is undefined, as in upstream's VM (quickjs-wasi is built without atomics), so there is no `Atomics.wait` to block the thread past a stop. |
| P5 limits; desktop polls/s | **Pass for JS-level loops** (see note) | Budget 2,000: `for(;;){}` stops after exactly 2,001 polls on both runs with `crash "InternalError: interrupted"`, and `while (true) await null` after 2,001 on both with `crash "Error: Execution interrupted"`. Both have `VmSession::exhausted()` set (F13), and a script within budget is not exhausted (`spin_stops_at_budget_deterministically`). A stop ends a VM that has been computing for 200 ms within **0.45–0.49 ms** (`stop_ends_computing_vm_within_50ms`). A 16 MiB heap bomb fails with `InternalError: out of memory`, caught and uncaught (`heap_bomb_is_out_of_memory`). Recursion 100,000 deep is a catchable `RangeError: Maximum call stack size exceeded` (`deep_recursion_is_range_error`). Desktop: **52,774 polls/s** for `for(;;){}` and 32,818 polls/s for `while (true) await null`, so the default budget of 100,000 is about 2–3 s of a JS-level loop here. **P5 holds only for JS-level loops.** QuickJS polls about once per 10,000 bytecode jumps or calls, and a built-in running in C does not poll at all, so a loop whose body is native work outruns both the stop and the budget. The review measured (2026-12-02, desktop): a loop of `JSON.stringify` ran 15.2 s, `indexOf` 9.8 s and `slice` 4.2 s before either limit took effect, and `new Array(2**32-1).join('')`, `reverse` and `copyWithin` on huge lengths did not end within 15 s. **The budget is not a time bound**: it counts polls, and native work spends few of them. `native_work_uses_little_budget` documents this with a bounded case: 400 `indexOf` scans of a 4 MiB string take about 2.9 s and use 0 polls more than `return 1`. A host-side wall clock with process isolation is the open question (Known gaps). **Decided (owner answer 9):** a separate killable process with a compute-time limit (Task 1b). |
| Emulator reference workload → `CODEMODE_COMPUTE_MS`; spawn and stop times | **Measured** (run.cloud API 36, `sdk_gphone64_x86_64`, debug APK with release-built Rust, 2026-12-03, `core` `codemode_spin_responsive`) | `codemode_reference_ms` **410.2**, 455.5 on the rerun at the final build and 391.7 in fix round 1 (16,777,458 bytes of JSON in 5 replies of 3,740,420 bytes, parsed, filtered to 50,968 rows and stringified; compute time as the host counts it). So `CODEMODE_COMPUTE_MS` = max(10,000, 5 × 410.2) rounded up to 5,000 = **10,000** (was 30,000). `codemode_spawn_ms` **103.5** (median of 10 cold spawns to `started`, 100.2–120.7; rerun 111.1), under 500, so no Known gap. `codemode_roundtrip_ms` **0.033** (50 echo calls, 2.4 ms in all; rerun 0.035). `codemode_stop_ms` **5.1** (rerun 4.4) (Stop during `new Array(2**32-1).join('')` until the isolated process is gone). The interrupt budget stays 100,000: it is not the time bound. Desktop, for comparison (debug build): reference 1,568.8 ms, spawn 8.6 ms, stop 0.37 ms. |
| Decision | **A′** | Upstream's prelude runs unmodified on the native VM with upstream's deterministic semantics; the plan proceeds. Fingerprint: `pidroid-native rquickjs 0.14.0, quickjs-ng 0.16.2, prelude 4dce1bde, layer fab26ef6, deterministic 1, stack 1048576, heap 67108864, budget 100000`. |

**Spike notes (where the code differs from the Task 1 text, and why):**

- **`Math.random` is quickjs-ng's own xorshift64\*, seeded as upstream seeds it.** That means state `seed + 1` with one draw taken for the hash seed (`quickjs.c` L2884–2888, L48976–49003; `vm.js` L72–74). It is not `prng(seed ^ 0x9e3779b9)`: upstream feeds that only to WASI `random_get` (`vm.js` L67, L82–90), which `Math.random` never reads. With mulberry32 the first value for seed 1 would be `0.18967728852294385` and fail upstream's pins (L133, L144).
- **F13:** `VmMessage` is exactly upstream's protocol. The budget is reported by `VmSession::exhausted()`, a flag kept outside the VM as in `inline.js` L18–31. `VmSession::polls()` and `VmSession::join()` exist for tests and Task 2.
- **`Date.parse` is a port of quickjs-ng's parser** (`quickjs.c` L57713–58180) that reads offset-less strings as UTC. Inverting the native result is impossible: two local strings can parse to the same instant across a DST change, such as `2026-03-08T06:30` and `07:30` in New York.
- **`atob`/`btoa`** are added with `JS_AddIntrinsicAToB`, because upstream's `Intrinsics.ALL` has them and rquickjs has no marker type for them.
- **Execute (non-deterministic) mode** mirrors upstream's `execute()`: there is no layer, `WeakRef` and `performance` are present, and the host's timezone applies (L156).
- **The fingerprint includes the layer's hash.**
- **`Atomics` is removed** after the intrinsics are added, to match upstream's VM (quickjs-wasi has no atomics).
- **What the VM hands the host is capped** (fix round 1). Upstream has no cap on call arguments or the script's result: its output cap (prelude L295–309: 16,777,216 characters, 100,000 items) covers only `text()`, `image()` and `console`. On a phone the host is the app process, so the bridge measures each string before copying it out (`JS_ToCStringLen` points into an ASCII string and builds any other in the VM's own capped heap, so the count is the same on every replay). With no upstream value to follow, the caps are 1 MiB (`MAX_CODEMODE_MESSAGE_BYTES`) for one call's arguments, the return value or the error, and 16 MiB (`MAX_CODEMODE_CALL_BYTES_PER_RUN`) for all call arguments of a run. Past either, the run ends with `crash "RangeError: the script sent the host too much: …"`. `for (;;) tools.echo(s)` with a 512 KiB `s` stops after the same 31 calls on every run (`call_bytes_per_run_are_capped`; `one_message_is_capped`; `output_under_the_prelude_cap_passes`).

## Entry criterion record

| Criterion (spec §7.8) | Where | Value | Date, device | Commit |
|---|---|---|---|---|
| A codemode script replays correctly after a kill | `lifecycle` `codemode_kill_replay`; desktop `kill_while_parked_replays_after_answer` | Desktop: pass. `Script completed`, `debug_count` ran once, `/files/r.md` = `1`; also `kill_mid_call_does_not_rerun_finished_calls`, `replay_keeps_clock_and_randomness`, `app_killed_while_child_runs_replays`, `fingerprint_change_refuses_resume`. Emulator: pass (`lifecycle` 8 of 8, Task 11 fix round 1, with nothing keeping the process awake, as on a phone). With the UI detached the agent was closed, then the service stopped and the wakelock released, 801 ms after the card (the close comes before the service stops, so the cached-apps freezer cannot land mid-close); the process was killed and started again by the driver 8,047 ms later; after `Allow once` the replayed script answered `Script completed` (no divergence) 824 ms after the restart, and `debug_count` ran once in all. Desktop: `codemode_waiting_on_card_suspends_before_the_service_stops`, `plan_applied_mid_close_keeps_the_service` (fix round 2) | Desktop: 2026-12-02, Linux x86_64 (`cargo test`); emulator: 2026-12-03, run.cloud API 36 `sdk_gphone64_x86_64` | d2c3567; emulator: the Task 11 commit |
| The agent stays responsive meanwhile | `core` `codemode_spin_responsive`; desktop `agent_stays_responsive_while_script_spins` | Desktop: pass. Another conversation's turn settled in 39 ms (JS spin) and 61 ms (native spin), with 20 `App::status()` calls each under 200 ms; the native spin ended at the 30 s compute limit (then the limit; 10 s since Task 11). Emulator: pass (`core` 10 of 10). During the native spin (`for(;;) s.indexOf("x")`), 20 `Native.status()` calls took 0–1 ms each (limit 250), the script was still running, and it ended 10,114 ms after its call with `Execution exceeded its compute time of 10000 ms` (limit plus 2 s: 12,000); `codemode_stop_ms` 4.4 (under 500). `codemode_child_isolated`: the child ran as uid 99002 (`isolated`), its connect to the mock was refused (`EACCES`) and the app's file was not reachable (`ENOENT`: the app's data dir is not visible to it) | Desktop: 2026-12-02, Linux x86_64 (`cargo test`); emulator: 2026-12-03, run.cloud API 36 `sdk_gphone64_x86_64` | d2c3567; emulator: the Task 11 commit |
| Same, on the Pixel 10 Pro | Pixel checklist item 37 | owner | owner | — |

## Known gaps after 2c

- **`device` built-in tools** still declare in code (Audit row). Moving them to the manifest needs a `{conversationId}` template placeholder (`notify`). That is a small follow-up plan.
- **A second real model provider needs Rust work:** an egress origin, a key binding and a `boot` default. No codemode work is needed (Task 5m).
- **A `generateImages` reply over the 4 MiB frame ends the run,** and the script can't catch it (Task 5m).
- **A kill while the run waits on the user but is not closed still counts as a Durable restart.** Since Task 11 fix round 1 the close comes at once, before the service stops, so the 30 s window and the cached-apps freezer gap are gone. What is left: the UI is attached (no close while it is; a swipe-away detaches it first, and the close then races the kill), a call is in flight (retried every 200 ms), a replay-unsafe call waits (never closed, owner answer 6), or the runtime gave no fresh report for the close (it failed 5 times in a row or took over 3 s; the close is given up and the normal plan applies until the wake state or the approvals change, a UI attaches or the agent boots again; final review M1).
- **A panic mid-close drops the agent without a clean close.** If the close for waiting on the user panics, the agent leaves the slot without `Agent::close`, so Durable counts that as a restart of the waiting tasks. The `Suspending` drop guard still lets the plan apply (`panicked_close_still_lets_the_plan_apply`). Rare and owner-visible only as one extra restart (final review M5).
- **`timeout_ms` does not kill a computing child.** `PidroidCodemodeSandbox` stops the child on Durable's abort signal and on its own close, not on upstream's `timeoutMs` (pi-durable `codemode.js` L271), which ends the run in `CodemodeSandboxBase` and stops a remote only at its next exchange. A script past its `timeout_ms` in native work runs on to the 10 s compute limit, and a timed-out execution still queued for a slot is not dequeued (Task 10 Minor 3). Bounded and harmless. Review Focus 7's "Stop kills within 200 ms" holds for Stop, not for `timeout_ms` (final review M6).
- **The core's image MIME allow-list is hand-copied** from upstream `IMAGE_SIGNATURES`. It should be derived from upstream.

## Owner questions

1. **Extension tools and the "pause and ask" helper.** Answered 2026-12-02 (below); refined by answer 4.
2. **Keep running in the background while a script waits on a card?** Answered 2026-12-02 (below).
3. **Which time zone do scripts see?** Answered 2026-12-02 (below).
4. **Should a plain web request from an extension wait for your answer?** Answered by owner direction 4 (below).
5. **May PiDroid's own machinery keep private access?**
   - Some built-ins are part of PiDroid itself, not tools an extension could replace: the approval gate, extension install, the tool-result stamp, the conversation list, standing instructions, the chat UI pipeline, codemode's sandbox, and image fitting. They use private APIs (Audit table).
   - **Recommended:** let them keep private access. Only tool extensions such as `web_fetch` must be buildable by anyone. Replacing the gate or the installer from an extension would let an extension switch off your approvals.
   - **Alternative:** make public APIs for these too. That is a large, open-ended job, and some of it would weaken the security model.
6. **What if PiDroid is stopped while a tool that cannot safely run twice waits on your card?**
   - A tool can declare that it is safe to run again from the start (most tools that only read, such as `web_fetch`). If PiDroid stops while such a tool waits on a card, it runs again later and picks up your answer without asking twice.
   - A tool that is not marked safe cannot be rerun (the upstream rule, and the default for extensions). If PiDroid is stopped while it waits, the call fails with "interrupted", and the agent has to try again, which asks again. PiDroid itself never stops such a call: it does not suspend while one waits. Android may still stop PiDroid in the background.
   - **Recommended:** accept this. Tell extension authors to declare what they need in advance (that card comes before the tool runs and survives any stop) or to mark read-only tools safe.
   - **Alternative:** keep PiDroid running in the background while such a tool waits. That goes against "fully pause" for these calls only, and the awake cap would still pause it after a while.
7. **Should a tool be able to ask, while it runs, for something its install card did not list?**
   - The card always shows exactly what is asked and which tool asks, and you decide each time. PiDroid does not compare requests with the extension's declared list (that per-extension check was deferred, OD-14).
   - **Recommended:** allow it in 2c. A web tool cannot list every page or redirect in advance, and the card is still your control.
   - **Alternative:** refuse any ask not covered by the extension's declared list, with patterns such as "any web page by GET". That is the deferred per-extension enforcement. It needs a manifest format change plus Rust checks: about one more task.
8. **Must an extension pass the call's signal to its web requests?**
   - PiDroid has to know which tool call a request belongs to, to show the card under that call. JavaScript in PiDroid has no way to find that out on its own, so a request names its call with the standard `signal` option (`fetch(url, { signal: context.abortSignal })`), which well-written tools pass anyway so that Stop cancels them.
   - A request without it belongs to no call: it gets no card and is refused, with a notice in the Inbox, as today.
   - **Recommended:** require the signal and say so in the extension guide and the error text.
   - **Alternative:** guess the call when the extension has exactly one call running. It works in simple cases, but it is wrong as soon as two calls run at once. Then a card could appear under the wrong call.
9. **How to bound a script's native work?** Answered 2026-12-02 (below).

## Owner answers (2026-12-02, binding)

1. "Our built-in extensions should be built the same way that external extensions would be built. web_fetch shouldn't be a special case. In other words, it should be possible to build a completely new replacement for the web_fetch extension that does the same thing but is not built-in, and it should work. Related to this, our web_fetch permission requests shouldn't be special from other network requests. They should be treated no different as any other extension trying to reach an address on the network. They should all go through the same permission and pop-up card flows."
2. "No, fully pause."
3. UTC, as recommended.
4. "Why does the extension need to know anything about redirect permissions at all? Shouldn't the extension be able to use standard APIs (e.g. fetch) and have the permission prompts show automatically by the PiDroid core?"
   - Design that follows: plain `fetch`, follow mode; the core files the card and the host call waits; waiting calls count as waiting on the user; a rerun reuses the stored answer.
   - Applied in "Core asks vs. the tool park" and Tasks 4–7.
5. Yes, PiDroid's own machinery keeps private access (recommended). Only tool extensions must be buildable by anyone.
6. Fail as "interrupted" and let the agent retry (recommended). Tools that only read, such as `web_fetch`, are marked safe to rerun.
7. Allow asks the install card did not list; the card decides (recommended).
8. Require the call's `signal` on web requests (recommended); the guide and the error text say so.
9. "Let's do the separate killable process."
   - Context: scripts only exchange messages with PiDroid, so no functionality gets harder.
   - Applied in Task 1b and the "VM runs in a separate process" scope decision. Task 2, Task 9 and Task 11 were also changed.

## Self-review

- **Spec, overview and owner-answer coverage:**

  | Item | Task |
  |---|---|
  | Spike A′ vs B with deterministic-mode checks | 1 |
  | VM off the agent thread, relayed calls, responsive agent (§7.8) | 1, 1b, 2, 9 |
  | Owner 9: VM in a killable process, compute-time limit, kill on Stop or a breach, re-run after the child dies | 1b, 2, 9, 11 |
  | Upstream journal, fingerprint and replay, unmodified | 2, 3, 9 |
  | Entry criterion: replay after a kill, agent responsive (§7.8) | 9 (desktop), 11 (emulator, Pixel) |
  | Single path for nested calls | 4, 6 |
  | Owner 1: internal APIs audited | Audit section |
  | Owner 1: one network flow for every extension | 4, 5 |
  | Owner 1: `web_fetch` on public APIs, plus the copy acceptance test | 5, 11 (J26) |
  | Owner 1: the Rust rule stated | "The rule Rust applies today, and after this plan" |
  | Owner 2: "waiting on you" idle, resume after a kill, no restart-limit loss | 7, 9, 11 |
  | Owner 3: UTC | 1, 10 |
  | Owner 4: plain `fetch`, core-filed cards, rerun matching, park only where needed, non-network capabilities | "Core asks vs. the tool park", 4, 5, 7 |
  | Codemode tool view | 8 |
  | Codemode default for chaining on cloud models (§7.8) | 3 |
  | `docs/codemode.md` | 10 |
  | Unit, integration, emulator journeys | 1–9, 11 |

- **Type consistency:**
  - The VM types (Task 1) move into `pidroid_codemode::wire` (Task 1b); `CodemodeSpawner`, `CodemodeProcess` and the frames (Task 1b) are used by Task 2; `CODEMODE_COMPUTE_MS` (Task 1b) is measured and set by Task 11.
  - `createSandbox` (Task 2) is used by Task 3 and `conformance.ts`.
  - The following come from Task 4:
    - `Broker::gate` without `nested`;
    - `file_approval`;
    - `Broker::ask`;
    - `waiting_tasks`, `waitingChanged` and `leaseOf`.
  - They are used by Tasks 5–7.
  - The signal binding (Task 5) is used by the shim only.
  - `isParked` (Task 6) and `isWaitingOnUser`/`reportedWake` (Task 7) are separate rules over `pi.live` and `inspect()`, both taking the blocked set.
  - `nestedTaskIds` and `ChatRow.approvals` (Task 8).
  - `debug_count` (Task 3) is used by Tasks 7, 9 and 11.
  - `codemode_budget` (Task 9).
- **Removed, with no compatibility path:**
  - `pidroidContext`;
  - `web_fetch`'s hop loop and gate imports;
  - `declareWebFetch`;
  - the `nested` key;
  - the manual-mode `pin_hop` map.
- **Review Focus:** each item has its test in its owning task (Tasks 1, 4, 5, 6, 7, 8, 9, 11).
- **Proportion:** signatures, values, copy and test names. The only code is the tool view JSON and two signatures.
