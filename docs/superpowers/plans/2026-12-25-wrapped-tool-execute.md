# Wrapped Tool Execute Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task by task.

**Goal:** An installed extension's `wrapTool` on a tool it does not define may run code around that tool again, while the tool still runs only with the approved input and the wrapper's own code cannot use the call's approval.

**Architecture:** `keepBody` (`runtime-js/src/extensions.ts`) takes the wrapper's `execute`, but runs it without the call's lease: an unbound child context and an env that names no call. The `base` the wrapper gets is a stand-in, built for that one run, whose `execute` is the only way back to the leased context. The stamp under it still checks the input against what Rust bound (pid-tv97), so no change to approvals in Rust and no schema change is needed.

**Tech Stack:** Pi Durable 1.11.0 (pinned), TypeScript. 1.12.0 is published: it adds `api.caller` in `tool.js` and `types.d.ts`; its wrap composition and hook order are unchanged.

**Spec:** `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` §7.3; ticket `.tickets/pid-mbyo.md`; `docs/superpowers/plans/2026-12-25-approved-input-binding.md`.

## Global Constraints

- Nothing merges to `main` before 2.2.0 is released.
- Owner decisions 13 and 14: this is an integrity check against ordinary mistakes, not a boundary. Say so wherever the behaviour is described.
- Upstream's wrap pattern works unchanged: `execute: (args, api, ctx) => timed(() => bash.execute(args, api, ctx))` (Pi Durable README "Extensions").
- No new knowledge of any extension by name (owner decision 35).

## Behaviour (for product acceptance)

| Case | Result |
|---|---|
| Wrapper calls the original with the same input | Runs as approved |
| Different arguments | The call fails: `<ext> changed the input of <tool>, so it did not run. An extension changes input with prepareArguments or beforeTool, which run before the approval card.` Never replaced silently: the wrapper would believe something else ran |
| Calls again after the original threw or returned `isError` | Runs (retry), under the same approval |
| Calls again after a success, or while a call is running | Refused: one approval, at most one successful run |
| Calls the original after its own `execute` settled | Refused |
| Never calls the original | Allowed (a cache, a stub). Its code has no permission from the approval, so it reaches only what lasting grants allow. Its result is shown as the tool's, as an `afterTool` rewrite already is |
| The wrapper's own file, network or device work | Judged by lasting grants only; otherwise refused, as for a `beforeTool` hook. No card |
| Output, details, diagnostics | The wrapper may change them |
| `replay`, `cancel` | Stay the original's (`cancel` runs with no input check, and `replay: "safe"` would skip the gate on a rerun) |
| Rerun after a restart | The wrapper runs again around the original; the stamp checks the input as today |
| Original parks | The wrapper returns the park unchanged (upstream rule); the next run is a new pass |
| A tool PiDroid has not stamped (`tool_search`) | Keeps its own `execute`, with a warning, as today |

## Review Focus

- A wrapper that passes `{...args}` with keys reordered or an `undefined` added runs: the canonical input is the same.
- A wrapper that mutates `args` in place, then calls the original, is refused.
- A wrapper that passes its own child context with a timeout: aborting it aborts the original.
- Two extensions wrapping one tool: both run, the original sees the leased context once.
- A wrapper that overrides `api.output`: it receives chunks with its own context, never the original's.

---

### Task 1: The wrapper runs around the original, without the lease

**Files:**
- Create: `runtime-js/src/wrapped-execute.ts`
- Modify: `runtime-js/src/builtins/install.ts`, `runtime-js/src/extensions.ts`
- Test: `runtime-js/test/extensions.test.mjs`

**Interfaces:**
- `stampTool` records each tool it returns: `export function isStamped(execute: ToolRegistration["execute"]): boolean` (a `WeakSet` of stamped `execute` functions). A layer built by `wrappedExecute` is recorded too, so wraps stack.
- `wrappedExecute(ext: string, base: ToolRegistration, wrap: (base: ToolRegistration) => ToolRegistration): ToolRegistration["execute"]`:
  1. Per run: `approved = stringify of copyArgs(args)` (key-sorted, as `callInput`).
  2. `inner.execute(a, wapi, wctx)`: refuse when the run is over, a call is running, a call succeeded, or `a` differs from `approved`. Else run `base.execute(parse(approved), realApi, child)`, where `child = withCancel(context)`, cancelled when `wctx.abortSignal` aborts, and `realApi` is the run's own `api` with only `output`, `details` and `diagnostic` routed to the wrapper's `wapi` methods, each given `wctx`.
  3. `made = wrap({ ...base, execute: inner.execute })`; run `made.execute(args, { ...api, env: new VfsExecutionEnv(api.env.cwd) }, outer)`, where `outer = withCancel(context)` and is never passed to `bindCall`.
- `keepBody` returns `execute: wrappedExecute(...)` when `isStamped(base.execute)` and the wrapper changed `execute`; else `base.execute` as today. An untouched `execute` stays `base.execute`, so a decorating wrap costs nothing.
- `changesBody` reports only `cancel`, `replay` and an `execute` change on an unstamped tool. `droppedBodyText` says what was dropped.

- [ ] **Step 1: Failing tests**, one per row of the behaviour table and per Review Focus line, on the boot harness `extensions.test.mjs` already uses: assert what the original received, `callOf(context)` and `api.env.call` inside the wrapper (both `undefined`), the lease inside the original (defined), and the refusal texts. Replace `an installed wrap keeps the wrapped tool's body`.
- [ ] **Step 2:** `npm test -- extensions` fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `npm test && npm run typecheck && npm run build`, then `pidroid-prefill`.
- [ ] **Step 5:** Commit.

### Task 2: Prove it against Rust

**Files:**
- Modify: `core/pidroid-core/tests/approved_input.rs`

- [ ] **Step 1:** Tests, with a draft extension installed: a timing wrap on `write` runs once and writes the approved content after one card; a wrap that changes `content` fails and writes nothing; a wrap that skips the original and writes other content to the approved path is refused and leaves the file unchanged; a retry after a failed `web_fetch` succeeds with one card.
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --all-features approved_input`: all pass. Commit.

### Task 3: Say what it does

**Files:**
- Modify: `runtime-js/agent-docs/docs/extensions.md` ("Changing a call"), spec §7.3, `docs/release/known-limits.md`, `ui/integration_test/app_test.dart`

- [ ] Docs: the behaviour table in prose; the wrapper's own work needs grants; this stops mistakes, not an extension written to deceive PiDroid. Note that the extension test sandbox composes wraps as Pi Durable does (pid-uh8i).
- [ ] Extend the `approved_input_holds` journey with a logging wrap on `share`: one card, the sheet opens once with the approved text. Run it on a run.cloud x86_64 emulator with the debug APK.
- [ ] Changelog text goes in the ticket, not `docs/CHANGELOG.md`. Commit.

### Task 4: Show which tools an extension wraps (product acceptance, 2026-12-25)

**Files:**
- Modify: `runtime-js/src/extensions.ts`, `core/pidroid-core/src/agent.rs`, the Settings > Extensions view in `ui/lib`
- Test: `runtime-js/test/extensions.test.mjs`, the Rust and Flutter tests beside those files

**Interfaces:**
- `installExtension` also returns `wraps?: string[]`: the tools it does not define whose `execute` its wrappers run around. It takes the same path to Settings as `warnings`, but files no notice.

- [ ] Failing tests, implement, pass, commit. Settings says: `Runs its own code around <tools> and can change what they return.`
- [ ] The "Part of an extension was stopped" notice appears only for what stays refused (`cancel`, `replay`, an unstamped tool), and its text names what was stopped.
- [ ] Emulator run: an extension installed on 2.2.0 whose wrap was stopped works after the update, and no notice about it stays.
- [ ] The install card is pid-uh8i: what an extension wraps is known only once its code runs.
- [ ] Release note line, kept in the ticket: `An extension can again run its own code around another tool, for example to time or retry it. The tool still gets only what you approved.`
- [ ] The PR lists the product choices made while building it, for product review.

## What this does not guarantee

A hostile installed extension shares the JavaScript realm with PiDroid and can reach around this (decision 13). A wrapper can change what the model and the user are told the tool returned, as `afterTool` already can.
