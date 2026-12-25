# Approved Input Binding Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A tool runs with exactly the input its approval was asked for; a changed call is refused or asked again.

**Architecture:** The approval gate moves to the end of the `beforeTool` chain, so it sees the final input and rewrites made by extensions show on the card. Independently of hook order, each gate pass and each tool execution sends the call's canonical input to Rust, which binds it to the task, stores its digest and refuses a different one. Installed extensions' wraps of other extensions' tools keep their decoration but not their own `execute`.

**Tech Stack:** Pi Durable 1.11.0 (also the latest published version, `npm view`, 2026-12-25), TypeScript, Rust, SQLite (`policy.db`).

**Spec:** `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` §7.3; ticket `.tickets/pid-tv97.md`.

## Root cause

The gate reads the input at one point, and Pi Durable lets the input change after it.

- `beforeTool` hooks run in extension selection order and each may replace `arguments` (pi-durable `dist/harness/tool.js`, `call` phase; `ToolHooks` in `dist/harness/types.d.ts`). The `approvals` extension is installed first, so every installed hook runs after it.
- `wrapTool` decorators compose over the winning tool (`dist/harness/agent.js`, `resolveAgent`), so a wrapper's `execute` runs after all hooks and chooses what the tool body receives.
- A replay-safe rerun runs `execute` from the stored checkpoint with no hooks (`tool.js`, `execute` phase).
- Rust never sees the call's input. `broker_check` receives the task, tool name, declared requests and agent text (`CheckArgs`, `broker/approvals.rs`). Its records are keyed by request, so an input change that leaves a request unchanged is invisible to it.
- Where the effect's own host call carries the changed value, Rust judges it afresh (a second card, or a lasting grant covers it). Where only the gate enforces a request (git's destructive-push card), nothing judges it again.

Upstream has no option to order a hook last, give it a priority or freeze arguments. Its own approval pattern keys the question by the arguments the gate saw ("other arguments, another question": README "Gates before a tool runs"; `test/examples/44-approval-gate.ts`), and README says that after a pass that runs, `beforeTool` never runs again.

## Global Constraints

- Enforced on the Rust side, not only by hook order.
- Covers built-ins, installed tools, MCP tools, code mode's nested calls, and reruns after a restart.
- Extensions that change input before approval keep working.
- Release 2.2.0: `policy.db` changes migrate from 2.1.0's schema (13); extend `SINCE_2_1_0` (CLAUDE.md "Data compatibility").
- Code comments describe the code as it is (CLAUDE.md "Code comments").

## What this does and does not guarantee

Put this in the PR description and §7.3.

- Rust verifies every **effect**: each host call is authorized on its actual values. That holds against any extension.
- Rust verifies the **input binding** on values the JavaScript runtime reports. That holds against hooks, wraps, reruns and ordinary extension bugs or rewrites.
- It does **not** hold against a hostile installed extension. Extensions share one JavaScript realm with the gate (`host.ts` header; `virtual-modules.ts`), so such code can replace globals and intrinsics that the gate uses, alter what the bundle sends Rust, or obtain a live call's lease. It can also act through its own tools, hooks and `pidroid:*` calls within the user's lasting grants, and can edit a conversation's extension selection. Only a separate realm per extension, or checks on the effect itself, close this.
- Requests only the gate enforces stay bound by the input check alone. An effect-side check is a follow-up (see "Follow-ups").

## Alternatives considered

| Design | Why not (alone) |
|---|---|
| Gate last only | Order-dependent; misses wraps and reruns; no Rust enforcement |
| Keep gate first, freeze its input | Breaks rewrites before approval: they could only happen after the gate |
| JS-only check with `api.memo` | No Rust enforcement |
| Re-ask on every change | A hook whose rewrite differs on each pass would ask forever |
| Rust parses the model's tool calls from egress | Duplicates every provider's wire format; nested and extension-provider calls are not there |
| Separate realm per extension | The real boundary, far larger than this fix |

## Review Focus

- A conversation folder change between approval and run, with a relative path: refused (the input includes `cwd`).
- An extension updated between a call and its replay-safe rerun: refused (the input includes the tool's owner and version).
- A call interrupted under 2.1.0 and rerun under 2.2.0: runs (no stored row means nothing was bound).
- A `beforeTool` hook that rewrites with a timestamp or random value, on a call that asks: refused with a clear message.
- A backup restored from 2.1.0 opens and migrates.

---

### Task 1: Failing tests

**Files:**
- Create: `core/pidroid-core/tests/approved_input.rs` (add to the integration test harness as its siblings are)

Scenarios come from the probe (`/tmp/tv97/tv97_probe.rs`: install a draft extension, script the model, read the cards and what reached the device or server).

- [ ] **Step 1: Write the tests**
  - `a_hooks_rewrite_is_what_the_first_card_shows`, for `share`, `open_url`, `web_fetch` (query and path): the first card's request carries the rewritten value; after `Allow(Once)` there is no second card, and the device or page server receives exactly that value.
  - `a_wrap_of_another_extensions_tool_cannot_change_its_input`, same tools: one card with the model's value; the effect uses it.
  - `a_git_push_runs_as_its_card_says`, hook and wrap routes, against `common::git_server`: with a hook the destructive card names the ref actually pushed; with a wrap the model's ref is pushed and every other ref is unchanged; a plain push never becomes a delete without a destructive card.
  - `an_mcp_call_and_a_code_mode_nested_call_show_the_final_input`.
  - `a_rewrite_that_differs_after_approval_is_refused`: hook appends a counter; after `Allow` the result contains `CapabilityDenied: The call changed after it was approved`, and nothing was sent.
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --all-features approved_input`. Expected: all FAIL (today the first card shows the model's value and a second card or no card follows).

### Task 2: Rust binds a call's input

**Files:**
- Create: `core/pidroid-core/src/broker/input.rs`
- Modify: `broker/approvals.rs` (`CheckArgs`, `gate_with`, `DenyReason`, `cancel_task`), `broker/mod.rs`, `policy/schema.rs`
- Test: unit tests in `broker/input.rs` and `policy/schema.rs`

**Interfaces:**
- Produces: `broker_check` accepts `input: Option<String>`; new deny reason `"changed"`.
- `SINCE_2_1_0` gains `CREATE TABLE call_inputs (task_id TEXT PRIMARY KEY, digest BLOB NOT NULL, released INTEGER NOT NULL DEFAULT 0);` and `VERSION` becomes 16.
- `pub(super) fn bind(tx: &Connection, task_id: &str, input: Option<&str>) -> Result<Bound, PolicyError>` with `enum Bound { Ok, Changed }`; `fn release(tx, task_id)`.

Rules, inside `gate_with`'s transaction, before planning requests:
- No row and `input` given: store its SHA-256. No row and no `input`: nothing to bind (extension runs).
- Row with the same digest: `Ok`.
- Different digest or missing input, and the row is `released` or any approval of the task is answered `allow`: `Changed` (verdict `deny`, reason `changed`, audited).
- Different digest otherwise: cancel the task's pending approvals, store the new digest, `Ok` (the call is asked about again).
- An `Allow` verdict sets `released`. `cancel_task` deletes the row.

- [ ] **Step 1: Write failing tests:** `same_input_runs`, `a_changed_input_after_allow_is_denied`, `a_changed_input_while_pending_files_a_new_card_and_cancels_the_old`, `a_changed_input_after_a_run_verdict_is_denied`, `the_binding_survives_a_restart`, `a_task_without_a_row_is_accepted`, `ending_a_task_forgets_its_input`; schema: a 2.1.0 database migrates and `check_schema` accepts 13 and 16.
- [ ] **Step 2:** Run them; expected FAIL. **Step 3:** Implement. **Step 4:** `cargo nextest run -p pidroid-core broker policy adversarial_approvals`; expected PASS.
- [ ] **Step 5: Commit.**

### Task 3: The runtime gates last and reports the input

**Files:**
- Modify: `runtime-js/src/approvals.ts`, `builtins/approvals/index.ts`, `builtins/install.ts`, `extensions.ts`, `harness-adapter.ts`
- Test: `runtime-js/test/gate.test.mjs`; tests that install `Approvals` and need the gate (`calendar`, `schedule`, `untrusted`)

**Interfaces:**
- `callInput(tool: string, owner: {ext: string; ver: string} | undefined, args: JsonObject, cwd: string): string`: JSON with object keys sorted at every depth; `JSON`/`Object` functions captured at module load.
- `gateCall(..., agentSays, input?: string)`; `ensureBound(taskId, conversationId, threadId, tool, context, input: string)` now makes a gate pass on **every** execution (no early return), binding the context only if unbound, and throwing on any verdict but `run`.
- `ApprovalGate` (name `approval-gate`): the `beforeTool` hook. `Approvals` keeps `afterTool` and its place.
- `bindRegistry(registry, last: Extension[])` with `[Stamp, ApprovalGate]`; every install re-installs both, in that order.
- `stampTool`: clone `args` once (`JSON.parse(JSON.stringify(args))`, order preserved, so MCP argument text is unchanged), compute `callInput` from the clone, call `ensureBound`, pass the clone to `tool.execute`. `cwd` is read as the gate reads it (`AgentDoc`).

- [ ] **Step 1: Write failing tests:** the gate is the last `beforeTool` handler after an install; `broker_check` carries `input` from the gate and from `execute`; a later mutation of the caller's object does not reach the tool.
- [ ] **Step 2-4:** fail, implement, `npm test && npm run typecheck`, then `npm run build` and `pidroid-prefill` (memory `prefilled-base-cache.md`).
- [ ] **Step 5: Commit.**

### Task 4: Installed wraps cannot replace another tool's body

**Files:**
- Modify: `runtime-js/src/extensions.ts`; `runtime-js/test/extensions.test.mjs`

For each installed `wraps` entry of kind `tool` whose target is not one of the extension's own tools:

```ts
wrapTool({ name: w.tool }, base => ({ ...w.wrap(base), execute: base.execute, cancel: base.cancel, replay: base.replay }))
```

A warning names the extension when its wrapper's `execute` is dropped. Description, schema, `prepareArguments` and `subject` decorations still apply; input changes belong in `prepareArguments` or `beforeTool`, both before the gate.

- [ ] Test `an_installed_wrap_keeps_the_wrapped_tools_body` (also `replay` and `cancel`), and that an extension's wrap of its own tool is unchanged. Fail, implement, pass, commit. Then run Task 1's tests: all PASS.

### Task 5: Docs, spec and emulator

**Files:**
- Modify: `runtime-js/agent-docs/docs/extensions.md` (lines on order, `beforeTool`, `wrapTool`, the gate), spec §7.3, `ui/integration_test/app_test.dart`, `ui/integration_test/shards.txt`

- [ ] Docs say: hooks run before the gate, so they see calls not yet approved; a rewrite shows on the card; it must be the same on every pass (memoize with `api.memo`); a wrap of another extension's tool cannot replace `execute`.
- [ ] Journey `approved_input_holds` (x86_64 run.cloud emulator, debug APK, mock model): install a draft whose hook rewrites `share` text; the card shows the rewritten text; Allow once opens the share sheet with it and no second card appears. Install a second draft with a wrap on `share`; the card and sheet carry the model's text. Force-stop while a card is pending, reopen, answer: it runs once with the shown text.
- [ ] Phase-end: `scripts/test.sh`.
- [ ] Release note: "What a tool runs now always matches its approval card. Extensions that change a call's input after approval are refused, and extensions can no longer replace how another extension's tool runs."

## What relies on rewriting input

- Built-ins: none rewrites arguments. `mcp-http`'s `beforeTool` only parks (it then runs before the gate, which is simpler); the test-only `DebugTools` hook only observes; `codemode` and `a2ui` change their own tool object, not through `wraps`. `edit`'s upstream `prepareArguments` runs before the gate either way.
- Shipped examples and test fixtures: none rewrites or wraps (`probe-ident` blocks).
- Installed extensions: `beforeTool` rewrites keep working and now show on the card. Non-deterministic rewrites of calls that ask are refused. Wraps replacing `execute` on another extension's tool stop doing so.
- Docs: `extensions.md` advertises rewriting and `wrapTool`, and states that no hook sees an unapproved call; that sentence becomes false.
- The extension test sandbox (`ext-test.ts`) runs upstream's composition, so a wrap's `execute` still runs there.

## Size

About 9 production files and 200 lines (Rust 100, TypeScript 100), about 450 lines of tests, one schema table.

## Follow-ups (ticket each when the work starts)

- Effect-side enforcement in Rust egress for destructive git pushes, so it no longer rests on the gate alone.
- A separate JavaScript realm for installed extensions.
- The install card lists an extension's hooks and wrapped tools.

## Open decisions

1. Wraps: drop `execute` (recommended), or keep it and only list it on the install card.
2. A change after approval: refuse (recommended), or ask again once.
3. Hooks seeing not-yet-approved calls (recommended: accept; they can already read the conversation and hold no lease).

## Required changes from the architecture review (2026-12-25)

These win over the tasks above. Open decisions are settled as recommended: wraps lose `execute` on other extensions'
tools, a change after approval is refused, and hooks may see calls not yet approved.

1. No follow-up ticket for running extensions in a separate realm (owner decision 13). File one for effect-side
   enforcement in Rust of destructive git pushes. Cite decisions 13 and 14 where the text says what is not guaranteed.
2. Claim no more than it does. Release note: "If an extension changes a tool call, the approval card now shows the
   changed call. A change made after you approve is refused." The architecture spec section 7.3 calls this an integrity
   check on values the runtime reports, not a boundary.
3. No `policy.db` row for every tool call (a plain read must not fail on a full disk). Keep a live call's digest with its
   in-memory lease record and persist it only with a filed approval. A live call's check needs no database access.
4. Upstream validates and coerces arguments again after the last `beforeTool`. The gate validates and coerces the same
   way (`validateToolArguments` from pi-ai, against the resolved tool) before it declares and digests. Test a hook that
   rewrites a value to a coercible type, and one the schema refuses (no card for a call that cannot run). Keep the check
   at `execute`.
5. Allow-list what a foreign wrap may change: start from the base tool and take only `description`, `parameters`,
   `prepareArguments` and `subject` from the wrap.

Recommended: keep the name `approvals` for the extension that holds the gate.

## Coordinator's requirements

- Say what this does and does not protect against (it stops ordinary rewrites after approval, not an extension written
  to deceive PiDroid) in the PR, the architecture spec, `docs/release/known-limits.md` and the extension install screen,
  which tells the user to install only code they trust.
- A wrap that loses `execute` gets an error or warning, shown where the user sees extension problems, that tells the
  author what to do.
- Any database version bump fits the single migration from 2.1.0; test the update from the 2.1.0 data fixture
  (`/mnt/project-files/fixtures-2.1.0/`, or the repo's own fixture test if there is one).

## Required changes from the code review (2026-12-25)

These win over the text above.

1. An extension's wraps of its own tools apply inside the stamp, so they may call `base.execute` with other arguments.
2. A dropped wrap body is also an Inbox notice, filed once, saying the extension tried to replace how another tool runs
   and the rest of it keeps working.
3. The release note is the one in `.tickets/pid-tv97.md`.
