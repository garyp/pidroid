# Extension Authoring Security — Phase 4: `/reload` + Capabilities on the Approval Sheet — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the activation half of the self-authoring flow — a `/reload` command that re-loads extensions and re-binds the running session (guarded against an in-flight turn), plus surfacing the requested capabilities on the extension write-approval sheet so the user sees what they are granting.

**Architecture:** Follow upstream pi's reload path as closely as practical. Upstream's `handleReloadCommand` (`node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/interactive-mode.js:4378`) guards on `isStreaming`/`isCompacting`, then calls **`this.session.reload({ beforeSessionStart })`** — the upstream `AgentSession.reload()` (`core/agent-session.js:2050`) emits `session_shutdown` (reason `"reload"`) to the current extension runner, calls **`resourceLoader.reload()`**, then `_buildRuntime(...)` to **swap in a fresh extension runner in place** (same session object, history preserved), and re-emits `session_start` (reason `"reload"`). PiDroid mirrors this: a `/reload` slash command → a `reload_extensions` Pi RPC → a worker handler that guards on `currentSession.isIdle` and calls `currentSession.reload({ beforeSessionStart })`. The one gap to close is that PiDroid's `OPFSResourceLoader.reload()` is currently a no-op, so it must be made to actually re-run `loadExtensionsAsync` (re-reading the OPFS bundles through the Phase-2 fail-closed pin check + Phase-3 capability scoping) — otherwise the in-place runner swap rebuilds from a stale extension list. Around the upstream call PiDroid does its own renderer re-sync (`syncRenderers()` + `materializeFromHistory`) and re-emits per-extension load refusals as `extension_error` events. Separately, the layer-2 write-gate parses the capability manifest **before** the approval sheet is shown and threads the declared capabilities through `ensureApproved` → `withApproval` → the `request_platform_approval` UI request, where `ApprovalSheet` renders them.

**Tech Stack:** TypeScript (worker realm + React UI), Vitest, Playwright, Android emulator suite. **No Rust changes** — the approval sheet is display-only (enforcement already lives in the Phase-2 pin), and `/reload` is pure worker/UI plumbing over the existing upstream `AgentSession.reload()` API.

## Enforcement boundary — read this

Nothing in Phase 4 changes the security boundary. `/reload` re-runs the **existing** fail-closed loader (Phase 2 hash-pin refuses unpinned/modified bundles; Phase 3 scopes capabilities) — it adds an *activation trigger*, not a new trust decision. Surfacing capabilities on the sheet is **UX transparency**, not enforcement: the pin already records and the loader already enforces the declared caps regardless of what the sheet shows. Do not describe either feature as adding a security control. The real boundary remains Rust (fs sandbox + egress) + the hash-pin; true in-realm capability enforcement is still the deferred v2 QuickJS isolation (spec §10.3).

## Follow upstream — read this

The reload implementation MUST use upstream's `AgentSession.reload({ beforeSessionStart })`, not a bespoke session-replacement (`switchSession`/`newSession`) workaround. Upstream keeps the same session object and swaps the extension runner in place; that is the behavior to match. The only PiDroid-specific additions layered on top are: (1) making `OPFSResourceLoader.reload()` non-empty so the OPFS bundles are actually re-read (upstream's Node loader re-reads; ours must too), (2) the worker-side idle guard + busy result, (3) PiDroid's renderer re-sync (`syncRenderers`/`materializeFromHistory`, which upstream's TUI does its own equivalent of), and (4) re-emitting loader errors as `extension_error` events. Do not reimplement reload semantics from scratch.

## Global Constraints

- **Phase 4 of 4** (spec `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md` §11, §17.1, §17.5, §17.7). Implements `/reload` (§11) with a mid-turn guard (§17.5, §17.7) and capabilities on the install sheet (§17.1).
- **Follow upstream pi's reload** (`handleReloadCommand` → `AgentSession.reload()`) as closely as practical — see the "Follow upstream" note above. This is an explicit user directive (2026-07-23).
- **Provenance is DEFERRED to a follow-up (Phase 4b)** by explicit user decision (2026-07-23). Do **not** build session provenance recording (network/cross-session exposure tracking) or a provenance row on the sheet in this phase. Capabilities-on-the-sheet is in scope; provenance is not.
- **`/reload` guards against an active turn** (spec §17.7): if `!currentSession.isIdle`, return a "busy" result and do **not** reload. Use `currentSession.isIdle` (the documented superset of upstream's `isStreaming || isCompacting` — it also covers retry and queued continuations) — **not** the UI-side `isStreaming`.
- **`/reload` re-binds in place via `currentSession.reload()`** — history preserved, same session object. Do not use `switchSession`/`newSession`.
- **`OPFSResourceLoader.reload()` must actually re-read** — it is currently a no-op; make it re-run `loadExtensionsAsync(lastCwd)` so upstream's in-place runner swap sees fresh bundles.
- **Per-extension load refusals surface loudly** (spec §17.6): after reload, re-emit each `resourceLoader.getExtensions().errors` entry as an `extension_error` event (naming the extension + reason). Never silent; never fail the whole reload.
- **No Rust changes.** The approval sheet is display-only. The pin still records only **after** approval clears (do not move `recordExtensionPin` before `ensureApproved`); only the manifest *parse* moves earlier so caps can be shown.
- **Capability vocabulary is fixed** (Phase 3): `events:current-session`, `sessions:all`, `network`, `ui`, `register-tool`, `register-command`. Do not invent capabilities.
- **#67 priming preserved.** `reload()`'s `loadExtensionsAsync` re-primes resource handles (spec §18 Phase-4 note). Drain the deferred-write buffer before reload (as fork/clone do) so a bundle written this session is flushed before the re-read.
- **Android verification MANDATORY** (touches `src/agent/**`). Task 7 authors + (if emulator present) runs the Android spec; else REPORT BLOCKED with the spec authored.
- TS strict, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters`. Never import `@earendil-works/pi-ai/compat`. Do not reorder `worker.ts` leading imports. Model identifier not in any committed artifact. Commits end with the `Co-Authored-By` + `Claude-Session` trailers already used on this branch.

---

## File Structure

- `src/pi-rpc/types.ts` — MODIFY: add `reload_extensions` to `PiRpcCommand`; add `ReloadExtensionsResult`; add `capabilities?: string[]` to `RequestPlatformApprovalParams`.
- `src/pi-rpc/client.ts` — MODIFY: add `reloadExtensions()` client method (returns `ReloadExtensionsResult`).
- `src/agent/opfs-resource-loader.ts` — MODIFY: store the last cwd from `loadExtensionsAsync`; make `reload()` re-run it (replace the no-op).
- `src/agent/pi-rpc-server.ts` — MODIFY: add the `reload_extensions` handler (idle guard + `currentSession.reload()` + renderer re-sync + re-emit `extension_error`); widen `withApproval` to carry `capabilities`; add `/reload` to the `get_commands` builtins.
- `src/agent/worker.ts` — MODIFY: widen `ensureApproved` to accept optional `capabilities` and pass them to `withApproval`.
- `src/agent/mount/layer-dispatcher.ts` — MODIFY: parse the manifest **before** `ensureApproved` for extension-bundle writes; pass the caps to `ensureApproved`; keep `recordExtensionPin` after approval. Widen the `ensureApproved` field type.
- `src/ui/slash-command-router.ts` — MODIFY: add a `reload_extensions` `SlashCommandAction` + `/reload` branch.
- `src/ui/ChatView.tsx` — MODIFY: dispatch `reload_extensions` (call the client, render a busy/reloaded/errors message).
- `src/ui/ExtensionUIHost.tsx` — MODIFY: thread `params.capabilities` into `<ApprovalSheet>`.
- `src/ui/ApprovalSheet.tsx` — MODIFY: render a "Requested capabilities" row when present.
- `docs/architecture/slash-commands.md` — MODIFY: flip `/reload` from "Not implemented" to implemented.
- `docs/architecture/security.md` — MODIFY: document `/reload` activation + capabilities-on-sheet (Phase 4).
- Tests: `tests/opfs-resource-loader-reload.test.ts` (CREATE), `tests/reload-extensions-handler.test.ts` (CREATE), `tests/slash-command-router.test.ts` (CREATE), `tests/with-approval.test.ts` (EXTEND), `tests/extension-pin-record.test.ts` (EXTEND for parse-order), `tests/approval-sheet.test.tsx` (CREATE or extend), `tests/e2e/extension-reload.spec.ts` (CREATE), `tests/e2e/extension-capabilities-sheet.spec.ts` (CREATE or fold into `extension-write-gate.spec.ts`), `tests/android/extension-reload.spec.ts` (CREATE).

---

## Interfaces (locked for this phase)

```ts
// src/pi-rpc/types.ts
export type ReloadExtensionsResult =
  | { status: "busy" }        // a turn is in flight; no reload happened
  | { status: "reloaded"; errors: Array<{ source: string; message: string }> };

// PiRpcCommand union — new member:
//   | { id: string; type: "reload_extensions" }

// RequestPlatformApprovalParams — new optional field:
//   capabilities?: string[];   // declared caps parsed from the bundle manifest (display-only)
```

```ts
// src/pi-rpc/client.ts
reloadExtensions(): Promise<ReloadExtensionsResult>;   // sendWithResult<ReloadExtensionsResult>({ type: "reload_extensions" })
```

```ts
// src/agent/opfs-resource-loader.ts — reload() re-reads (was a no-op)
async reload(): Promise<void>;   // re-runs loadExtensionsAsync(this._lastCwd) when a cwd is known
```

```ts
// src/agent/pi-rpc-server.ts — withApproval gains an optional capabilities arg (threaded to the UI params)
export async function withApproval<T>(
  fn: () => Promise<T>,
  requestUI: (method: "request_platform_approval", params: RequestPlatformApprovalParams) => Promise<{ token: string; lifetime: "once" | "session" | "project" }>,
  capabilities?: string[],
): Promise<T>;
```

```ts
// src/agent/mount/layer-dispatcher.ts — the ensureApproved field/ctor param widens:
//   ensureApproved: (action: string, target: string, capabilities?: string[]) => Promise<void>
```

```ts
// src/ui/slash-command-router.ts — new SlashCommandAction member:
//   | { type: "reload_extensions" }
```

Capability → surface unchanged from Phase 3. `/reload` re-runs the existing loader; it introduces no new capability semantics.

---

### Task 1: `reload_extensions` wire command + client method + result type

**Files:** Modify `src/pi-rpc/types.ts`, `src/pi-rpc/client.ts`.

**Interfaces:** Produces the `reload_extensions` command, `ReloadExtensionsResult` type, and `client.reloadExtensions()`. Consumed by Tasks 3–4.

- [ ] **Step 1: Add the wire types** — in `src/pi-rpc/types.ts`, add to the `PiRpcCommand` union (near the lifecycle commands like `new_session`):

```ts
  | { id: string; type: "reload_extensions" }
```

and add the result type near the other exported result types:

```ts
export type ReloadExtensionsResult =
  | { status: "busy" }
  | { status: "reloaded"; errors: Array<{ source: string; message: string }> };
```

- [ ] **Step 2: Add the client method** — in `src/pi-rpc/client.ts`, mirror an existing `sendWithResult` caller:

```ts
  reloadExtensions(): Promise<ReloadExtensionsResult> {
    return this.sendWithResult<ReloadExtensionsResult>({ type: "reload_extensions" } as Omit<PiRpcCommand, "id">);
  }
```

Import `ReloadExtensionsResult` from `../pi-rpc/types` (add to the existing import if present).

- [ ] **Step 3: Typecheck** — Run: `npx tsc --noEmit`. Expected: clean (if the worker switch has a `never` exhaustiveness guard and errors, Task 3 resolves it — otherwise clean now).

- [ ] **Step 4: Commit**

```bash
git add src/pi-rpc/types.ts src/pi-rpc/client.ts
git commit -m "Add reload_extensions RPC command + client method + result type"
```

---

### Task 2: `OPFSResourceLoader.reload()` actually re-reads

**Files:** Modify `src/agent/opfs-resource-loader.ts`. Test: create `tests/opfs-resource-loader-reload.test.ts`.

**Interfaces:** Produces a non-empty `reload()` that re-runs `loadExtensionsAsync(lastCwd)`. Consumed by upstream `AgentSession.reload()` (called in Task 3). Reuses the existing `loadExtensionsAsync(cwd)` and `getExtensions()`.

**Why:** Upstream `AgentSession.reload()` calls `resourceLoader.reload()` then rebuilds the extension runner from `getExtensions()`. PiDroid's `reload()` is a no-op, so the rebuild would use the stale cached `_extensionsResult`. Making `reload()` re-run `loadExtensionsAsync` refreshes that cache (re-reading OPFS bundles through the Phase-2 pin check + Phase-3 scoping, and resetting renderers) exactly as upstream's Node loader re-reads on reload.

- [ ] **Step 1: Write the failing test** — `tests/opfs-resource-loader-reload.test.ts`. Model OPFS/pin setup on `tests/opfs-resource-loader-extensions.test.ts`. Construct a loader, `await loadExtensionsAsync("/")` once, then write/register a NEW approved (pinned) bundle into OPFS, call `await loader.reload()`, and assert `getExtensions().extensions` now includes the new extension (i.e. reload re-read). Also assert `reload()` before any `loadExtensionsAsync` call does not throw (no cwd yet → no-op).

```ts
it("reload() re-runs loadExtensionsAsync and picks up a newly-added pinned bundle", async () => {
  const loader = makeLoaderWithApprovingPin();      // helper from the extensions test
  await loader.loadExtensionsAsync("/");
  expect(loader.getExtensions().extensions.map((e) => e.name)).not.toContain("late");
  await writePinnedBundle("late", "/* @pidroid-manifest {\"capabilities\":[]} */\nmodule.exports=()=>{};");
  await loader.reload();
  expect(loader.getExtensions().extensions.map((e) => e.name)).toContain("late");
});

it("reload() before first load is a no-op (no cwd known yet)", async () => {
  const loader = makeLoaderWithApprovingPin();
  await expect(loader.reload()).resolves.toBeUndefined();
});
```

- [ ] **Step 2: Run to verify it fails** — `npx vitest run tests/opfs-resource-loader-reload.test.ts`. Expected: FAIL (reload is a no-op; the new bundle is not picked up).

- [ ] **Step 3: Implement** — in `src/agent/opfs-resource-loader.ts`, add a `_lastCwd` field, set it at the top of `loadExtensionsAsync`, and replace the no-op `reload()`:

```ts
  private _extensionsResult: LoadExtensionsResult | null = null;
  private _lastCwd: string | null = null;
```

```ts
  async loadExtensionsAsync(cwd: string): Promise<LoadExtensionsResult> {
    this._lastCwd = cwd;
    resetRegisteredRenderers();
    // ... unchanged body ...
  }
```

```ts
  /**
   * Re-read extensions from OPFS, matching upstream ResourceLoader.reload().
   * Upstream's Node loader re-reads its resource dirs on reload; ours re-runs
   * loadExtensionsAsync for the last-loaded cwd so AgentSession.reload()'s
   * in-place extension-runner swap rebuilds from a FRESH extension list (fresh
   * ExtensionRuntime, renderers reset, pins re-checked). A no-op here would
   * leave the runner rebuilding from the stale cached result. Before the first
   * load no cwd is known, so it is a safe no-op.
   */
  async reload(): Promise<void> {
    if (this._lastCwd !== null) {
      await this.loadExtensionsAsync(this._lastCwd);
    }
  }
```

- [ ] **Step 4: Run to verify it passes** — `npx vitest run tests/opfs-resource-loader-reload.test.ts tests/opfs-resource-loader-extensions.test.ts`. Expected: PASS (and no regression in the existing loader tests).

- [ ] **Step 5: Commit**

```bash
git add src/agent/opfs-resource-loader.ts tests/opfs-resource-loader-reload.test.ts
git commit -m "OPFSResourceLoader.reload() re-reads extensions (match upstream reload)"
```

---

### Task 3: Worker `reload_extensions` handler (upstream `session.reload()` + idle guard + loud errors)

**Files:** Modify `src/agent/pi-rpc-server.ts`. Test: create `tests/reload-extensions-handler.test.ts`.

**Interfaces:** Consumes the `reload_extensions` command (Task 1) and the non-empty `resourceLoader.reload()` (Task 2, invoked indirectly by `currentSession.reload()`). Produces the worker behavior: idle-guard busy result, upstream in-place reload, renderer re-sync, `extension_error` re-emit, `ReloadExtensionsResult` ack.

**Context (verified):**
- `currentSession.isIdle: boolean` (upstream `AgentSession`) — true when no active run/retry/auto-compaction/queued continuation. Upstream's TUI guards on `isStreaming || isCompacting`; `isIdle` is the safer superset.
- `currentSession.reload(options?: { beforeSessionStart?: () => void | Promise<void> }): Promise<void>` — upstream in-place reload (emits `session_shutdown` reason `"reload"`, calls `resourceLoader.reload()`, swaps the extension runner, re-emits `session_start` reason `"reload"`). Same session object; history preserved.
- `syncRenderers(): void` (`pi-rpc-server.ts:279`) — pulls the re-registered renderer map (repopulated by `loadExtensionsAsync` inside `reload()`) into `surfaceRuntime`. Idempotent (`hasRenderer` guard).
- `materializeFromHistory(session): void` (`pi-rpc-server.ts:758`) — re-syncs renderers + resets surfaces + re-materializes display:true custom-message surfaces from history.
- `drainWriteBuffer()` (imported from `../stubs/node-fs`; used by fork/clone) — flush deferred OPFS writes so a bundle written this session is on disk before the re-read.
- `options.resourceLoader?.getExtensions(): { extensions; errors: Array<{ path; error }> }`, `sendEvent(port, event)`, `ackResult(result)` — in scope.

- [ ] **Step 1: Write the failing test** — `tests/reload-extensions-handler.test.ts`. Model the harness on `tests/pi-rpc-custom-message-entry.test.ts` (fake runtime + `createInMemoryChannel` + `createPiRpcServer`). Extend the fake `currentSession` with a mutable `isIdle` and a `reload` spy; pass a fake `resourceLoader` whose `getExtensions()` returns one error.

```ts
async function sendReload(clientPort: MessagePort, id = "r1"): Promise<ReloadExtensionsResult> {
  return new Promise((resolve) => {
    const prev = clientPort.onmessage;
    clientPort.onmessage = (ev) => {
      const { data } = ev;
      if (data?.type === "response" && data.id === id) resolve(data.result as ReloadExtensionsResult);
      else if (typeof prev === "function") prev.call(clientPort, ev);
    };
    clientPort.postMessage({ type: "reload_extensions", id });
  });
}

it("returns busy and does NOT reload when a turn is in flight", async () => {
  const { session, runtime } = makeFakeReloadRuntime({ isIdle: false });
  const { port1, port2 } = createInMemoryChannel();
  createPiRpcServer({ port: port1, runtime, resourceLoader: makeLoader([]) });
  const result = await sendReload(port2 as never);
  expect(result).toEqual({ status: "busy" });
  expect(session.reload).not.toHaveBeenCalled();
});

it("calls session.reload() and re-emits loader errors when idle", async () => {
  const { session } = makeFakeReloadRuntime({ isIdle: true });
  const loader = makeLoader([{ path: "resources/extensions/bad.js", error: "refused: extension 'bad' is not approved" }]);
  const { port1, port2 } = createInMemoryChannel();
  const events: PiRpcEvent[] = [];
  (port2 as never as MessagePort).addEventListener?.("message", () => {}); // if needed
  createPiRpcServer({ port: port1, runtime: makeRuntime(session), resourceLoader: loader });
  const result = await sendReload(port2 as never); // collect extension_error events off the same port
  expect(session.reload).toHaveBeenCalled();
  expect(result).toMatchObject({ status: "reloaded", errors: [{ source: "resources/extensions/bad.js" }] });
});
```

(Capture all port messages into an array and filter for `extension_error` + the `response`, mirroring the existing test's `receivedEvents` pattern, if wiring two listeners is awkward.)

- [ ] **Step 2: Run to verify it fails** — `npx vitest run tests/reload-extensions-handler.test.ts`. Expected: FAIL (`reload_extensions` unhandled).

- [ ] **Step 3: Implement** — in `src/agent/pi-rpc-server.ts`, add a case to the `handleCommand` switch (near `switch_session`):

```ts
      case "reload_extensions": {
        // Mid-turn guard (spec §17.7). Upstream's TUI guards on isStreaming ||
        // isCompacting; isIdle is the documented superset (also retry + queued
        // continuations). Never reload while a run is in flight.
        if (!currentSession.isIdle) {
          return ackResult({ status: "busy" } satisfies ReloadExtensionsResult);
        }
        // Flush any bundle written this session so the re-read sees it.
        await drainWriteBuffer();
        // Upstream in-place reload: emits session_shutdown(reason:"reload"),
        // re-reads resources via resourceLoader.reload() (now non-empty, Task
        // 2), swaps the extension runner, re-emits session_start(reason:
        // "reload"). Same session object; history preserved. beforeSessionStart
        // re-syncs PiDroid's renderer map so session_start handlers that append
        // surfaces render with the fresh renderers.
        await currentSession.reload({ beforeSessionStart: () => syncRenderers() });
        // Re-materialize surfaces from history with the (possibly changed)
        // renderers, matching the post-rebind path used by switch/new/fork.
        materializeFromHistory(currentSession);
        // Loud, per-extension refusal surfacing (spec §17.6): the reload path
        // does not re-emit loader errors on its own.
        const errors = (options.resourceLoader?.getExtensions().errors ?? []).map((e) => ({
          source: e.path,
          message: e.error,
        }));
        for (const e of errors) {
          sendEvent(port, { type: "extension_error", source: e.source, message: e.message });
        }
        return ackResult({ status: "reloaded", errors } satisfies ReloadExtensionsResult);
      }
```

Import `ReloadExtensionsResult` from `../pi-rpc/types` (add to the existing type import). **During implementation, confirm** `currentSession.reload` exists on the runtime's session type (it is upstream `AgentSession.reload`); if the PiDroid `AgentSession` type alias does not surface it, widen the local type or cast narrowly with a comment.

- [ ] **Step 4: Run to verify it passes** — `npx vitest run tests/reload-extensions-handler.test.ts`. Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/pi-rpc-server.ts tests/reload-extensions-handler.test.ts
git commit -m "Worker reload_extensions handler: upstream session.reload() + idle guard + loud errors"
```

---

### Task 4: Slash command wiring (`/reload` router + ChatView dispatch + get_commands)

**Files:** Modify `src/ui/slash-command-router.ts`, `src/ui/ChatView.tsx`, `src/agent/pi-rpc-server.ts` (`get_commands` builtins). Test: create `tests/slash-command-router.test.ts`.

**Interfaces:** Consumes `client.reloadExtensions()` + `ReloadExtensionsResult` (Task 1). Produces the `/reload` UX.

- [ ] **Step 1: Write the failing router test** — create `tests/slash-command-router.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { routeSlashCommand } from "../src/ui/slash-command-router";

describe("routeSlashCommand /reload", () => {
  it("routes /reload to reload_extensions", () => {
    expect(routeSlashCommand("/reload", [])).toEqual({ type: "reload_extensions" });
  });
  it("routes /reload with trailing whitespace", () => {
    expect(routeSlashCommand("/reload   ", [])).toEqual({ type: "reload_extensions" });
  });
  it("does not match /reloadfoo", () => {
    expect(routeSlashCommand("/reloadfoo", [])).not.toEqual({ type: "reload_extensions" });
  });
});
```

- [ ] **Step 2: Run to verify it fails** — `npx vitest run tests/slash-command-router.test.ts`. Expected: FAIL.

- [ ] **Step 3: Implement the router branch** — in `src/ui/slash-command-router.ts`, add to the `SlashCommandAction` union:

```ts
  | { type: "reload_extensions" }
```

and add a branch in `routeSlashCommand` (mirroring the `/clear` exact-command style, before the unknown-command fallthrough):

```ts
  if (command === "reload") {
    return { type: "reload_extensions" };
  }
```

(Use the file's normalized command variable so trailing whitespace/args match the `/clear` branch's handling.)

- [ ] **Step 4: Run the router test** — `npx vitest run tests/slash-command-router.test.ts`. Expected: PASS.

- [ ] **Step 5: Dispatch in ChatView** — in `src/ui/ChatView.tsx`, in the `switch (action.type)` block, add a case calling the client and rendering a synthetic assistant message via the SAME helper the `show_message` case uses:

```tsx
      case "reload_extensions": {
        const result = await client.reloadExtensions();
        const text =
          result.status === "busy"
            ? "⚠ Busy — try again when the agent is idle."
            : result.errors.length === 0
              ? "✓ Extensions reloaded."
              : `⚠ Extensions reloaded — ${result.errors.length} skipped:\n` +
                result.errors.map((e) => `• ${e.source}: ${e.message}`).join("\n");
        showLocalMessage(text); // use ChatView's existing show_message helper name
        break;
      }
```

Verify the exact helper name ChatView uses for `show_message` and reuse it; do not invent a new mechanism.

- [ ] **Step 6: Add `/reload` to the command list** — in `src/agent/pi-rpc-server.ts`, the `get_commands` handler's `builtins` array (alongside `/help`, `/clear`). Add, matching the exact object shape:

```ts
      { name: "/reload", description: "Reload extensions and re-bind the current session" },
```

- [ ] **Step 7: Build** — `npm run build`. Expected: clean.

- [ ] **Step 8: Commit**

```bash
git add src/ui/slash-command-router.ts src/ui/ChatView.tsx src/agent/pi-rpc-server.ts tests/slash-command-router.test.ts
git commit -m "Wire /reload: router branch, ChatView dispatch, get_commands entry"
```

---

### Task 5: Capabilities on the extension write-approval sheet

**Files:** Modify `src/agent/mount/layer-dispatcher.ts`, `src/agent/worker.ts`, `src/agent/pi-rpc-server.ts` (`withApproval`), `src/pi-rpc/types.ts` (`RequestPlatformApprovalParams`), `src/ui/ExtensionUIHost.tsx`, `src/ui/ApprovalSheet.tsx`. Tests: extend `tests/with-approval.test.ts`; extend `tests/extension-pin-record.test.ts` (parse-order); create/extend an ApprovalSheet render test.

**Interfaces:** Consumes `parseCapabilityManifest` (Phase 3). Produces `capabilities` on the approval request through to the sheet. **No Rust change.** The pin is still recorded only after approval.

**Ordering invariant (critical):** move only the manifest **parse** before `ensureApproved`; keep `recordExtensionPin` **after** approval. Never pin content the user has not approved.

- [ ] **Step 1: Write the failing plumb test** — extend `tests/with-approval.test.ts`: when `withApproval(fn, requestUI, ["ui","network"])` and `fn` throws `NeedsApproval:t:write_extensions:resources/extensions/foo.js` once then succeeds, assert `requestUI` received `params.capabilities === ["ui","network"]` (and `action`/`target`/`description` unchanged).

```ts
it("threads capabilities into the approval request params", async () => {
  let calls = 0;
  const requestUI = vi.fn().mockResolvedValue({ token: "t", lifetime: "once" });
  const fn = vi.fn(async () => {
    if (calls++ === 0) throw new Error("NeedsApproval:t:write_extensions:resources/extensions/foo.js");
    return "ok";
  });
  const out = await withApproval(fn, requestUI, ["ui", "network"]);
  expect(out).toBe("ok");
  expect(requestUI).toHaveBeenCalledWith("request_platform_approval", expect.objectContaining({
    action: "write_extensions", target: "resources/extensions/foo.js", capabilities: ["ui", "network"],
  }));
});
```

- [ ] **Step 2: Run to verify it fails** — `npx vitest run tests/with-approval.test.ts`. Expected: FAIL (no `capabilities` param).

- [ ] **Step 3: Add the wire field** — in `src/pi-rpc/types.ts`, add to `RequestPlatformApprovalParams`:

```ts
  /** Declared capabilities parsed from the bundle manifest (display-only; not enforced here). */
  capabilities?: string[];
```

- [ ] **Step 4: Widen `withApproval`** — in `src/agent/pi-rpc-server.ts`:

```ts
export async function withApproval<T>(
  fn: () => Promise<T>,
  requestUI: (method: "request_platform_approval", params: RequestPlatformApprovalParams) => Promise<{ token: string; lifetime: "once" | "session" | "project" }>,
  capabilities?: string[],
): Promise<T> {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      return await fn();
    } catch (err) {
      const parsed = parseNeedsApproval(String(err));
      if (!parsed) throw err;
      await requestUI("request_platform_approval", {
        token: parsed.token,
        action: parsed.action,
        target: parsed.target,
        description: describeAction(parsed.action, parsed.target),
        ...(capabilities && capabilities.length > 0 ? { capabilities } : {}),
      });
    }
  }
  throw new Error("approval retry budget exhausted");
}
```

- [ ] **Step 5: Run the plumb test** — `npx vitest run tests/with-approval.test.ts`. Expected: PASS.

- [ ] **Step 6: Widen `ensureApproved` + reorder the dispatcher.** In `src/agent/worker.ts`:

```ts
  const ensureApproved = (action: string, target: string, capabilities?: string[]): Promise<void> =>
    withApproval(
      async () => {
        await invoke("approval_enforce", { action, target });
      },
      (method, params) =>
        server!.requestUI<{ token: string; lifetime: "once" | "session" | "project" }>(method, params),
      capabilities,
    );
```

In `src/agent/mount/layer-dispatcher.ts`, widen the `ensureApproved` field/ctor param type to `(action: string, target: string, capabilities?: string[]) => Promise<void>`, and reorder `writeFile` so the manifest is parsed before approval and the pin stays after approval:

```ts
  async writeFile(path: string, content: Uint8Array): Promise<void> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.write) this.denyWrite(entry.prefix);

    // Parse the manifest up front (from bytes we already hold) so the approval
    // sheet can show the requested capabilities. Parsing is not a trust
    // decision — the pin below is still recorded only AFTER approval.
    const extMatch = decision.requiresApproval ? EXT_BUNDLE_RE.exec(path) : null;
    let extInfo: { name: string; hash: string; caps: string[] } | null = null;
    if (extMatch) {
      const decoded = new TextDecoder().decode(content);
      extInfo = {
        name: extMatch[1]!,
        hash: await sha256Hex(decoded),
        caps: parseCapabilityManifest(decoded).capabilities,
      };
    }

    if (decision.requiresApproval) {
      await this.ensureApproved(scopeForPrefix(entry.prefix), path, extInfo?.caps);
    }
    if (extInfo) {
      await this.recordExtensionPin(extInfo.name, extInfo.hash, extInfo.caps);
    }

    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
      return drv.writeFile(rel, content, {});
    }
    await this.invokeFn("fs_write_bytes", wrapBinaryInvokeBody(encodeBinaryEnvelope({ path }, content)));
  }
```

- [ ] **Step 7: Guard the parse-order invariant** — extend `tests/extension-pin-record.test.ts`: with a manifest bundle and an `ensureApproved` spy recording call order, assert `ensureApproved` is called with the caps array AND `recordExtensionPin` is called AFTER `ensureApproved` resolves. Model on the existing ordering assertions.

- [ ] **Step 8: Render on the sheet.** In `src/ui/ExtensionUIHost.tsx`, thread `capabilities` from the `request_platform_approval` params into `<ApprovalSheet capabilities={params.capabilities} .../>`. In `src/ui/ApprovalSheet.tsx`, add `capabilities?: string[]` to `Props` and render a row inside the existing `<dl class="approval-detail">` (after Target), only when non-empty:

```tsx
        {capabilities && capabilities.length > 0 && (
          <>
            <dt>Requested capabilities</dt>
            <dd className="approval-capabilities">{capabilities.join(", ")}</dd>
          </>
        )}
```

- [ ] **Step 9: Sheet render test** — create/extend `tests/approval-sheet.test.tsx` (jsdom + React Testing Library; model on an existing `.test.tsx`): render `<ApprovalSheet capabilities={["ui","network"]}>` and assert `ui, network` appears under "Requested capabilities"; render without `capabilities` and assert no such row.

- [ ] **Step 10: Build + run affected tests** — `npm run build && npx vitest run tests/with-approval.test.ts tests/extension-pin-record.test.ts tests/approval-sheet.test.tsx`. Expected: PASS.

- [ ] **Step 11: Commit**

```bash
git add src/pi-rpc/types.ts src/agent/pi-rpc-server.ts src/agent/worker.ts src/agent/mount/layer-dispatcher.ts src/ui/ExtensionUIHost.tsx src/ui/ApprovalSheet.tsx tests/with-approval.test.ts tests/extension-pin-record.test.ts tests/approval-sheet.test.tsx
git commit -m "Surface requested capabilities on the extension write-approval sheet"
```

---

### Task 6: Playwright E2E — reload activation + capabilities on the sheet

**Files:** Create `tests/e2e/extension-reload.spec.ts`; create `tests/e2e/extension-capabilities-sheet.spec.ts` (or add to `extension-write-gate.spec.ts`).

- [ ] **Step 1: Write the reload spec** — model on `tests/e2e/extension-pin.spec.ts` + `tests/e2e/extension-capabilities.spec.ts`. Scenarios:
  1. **Happy path:** approve-write a user bundle with a manifest declaring `["register-command"]` that registers `/greet`; run `/reload`; assert the "✓ Extensions reloaded" message and that `/greet` now appears in the command list / is invokable — proving the in-place `session.reload()` picked up the new bundle and re-bound the runner.
  2. **Busy path:** drive a turn in flight (long mock-LLM stream) and run `/reload`; assert the "Busy — try again when the agent is idle" message and that the session/history is unchanged.
  3. **Refusal path:** seed an unpinned/tampered bundle; run `/reload`; assert the "N skipped" message names the extension and a `.extension-error-item` appears in Diagnostics.

- [ ] **Step 2: Write the sheet spec** — drive an approved extension write whose manifest declares `["ui","network"]`; assert the approval sheet shows "Requested capabilities" with `ui, network` (mirror `extension-write-gate.spec.ts`'s sheet assertions).

- [ ] **Step 3: Run** — `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npm run test:e2e -- extension-reload extension-capabilities-sheet` (adjust the `chromium-<n>` dir). Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/extension-reload.spec.ts tests/e2e/extension-capabilities-sheet.spec.ts tests/e2e/fixtures/tauri-mock.ts
git commit -m "E2E: /reload activation (happy/busy/refusal) + capabilities on the approval sheet"
```

---

### Task 7: Android emulator verification (MANDATORY)

**Files:** Create `tests/android/extension-reload.spec.ts`.

- [ ] **Step 1: Ensure an emulator** — `$HOME/Android/Sdk/platform-tools/adb devices`; start one if absent (see AGENTS.md). If genuinely unavailable, author + `tsc`-verify the spec and REPORT BLOCKED (defer the on-device run to CI) — do NOT fabricate a pass.

- [ ] **Step 2: Write the spec** — model on `tests/android/extension-pin.spec.ts` + `tests/android/extension-capabilities.spec.ts`. Over real Tauri IPC + the real Rust pin store: write a manifest-bearing bundle declaring `["register-command"]`, record its pin via the real `pin_extension` + in-page SHA-256, run `/reload`, and assert the declared command becomes available after reload (real in-WebView `session.reload()` over CSP); assert an unpinned bundle is skipped with a real `extension_error` diagnostic; assert the approval sheet (on the write) shows the requested capabilities row.

- [ ] **Step 3: Run** — `npm run test:android -- extension-reload`. Expected: PASS (or BLOCKED with the spec authored).

- [ ] **Step 4: Commit**

```bash
git add tests/android/extension-reload.spec.ts
git commit -m "Android: /reload activation + capabilities on the approval sheet over real IPC"
```

---

### Task 8: Docs + final verification

**Files:** Modify `docs/architecture/slash-commands.md`, `docs/architecture/security.md`, `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md` (status note).

- [ ] **Step 1: Update `slash-commands.md`** — change the `/reload` row from "Not implemented / Deferred" to implemented: it dispatches a `reload_extensions` RPC that calls upstream `AgentSession.reload()` in place (history preserved), guarded on `currentSession.isIdle`, re-emits per-extension load refusals, and re-syncs renderers. Note it's the activation half of on-device extension authoring and that PiDroid follows upstream's reload path (`handleReloadCommand` → `session.reload()`).

- [ ] **Step 2: Update `security.md`** — add a short "Phase 4 — activation" note to the extension section: `/reload` re-runs the fail-closed loader (Phase 2 pin refusal + Phase 3 scoping unchanged) via upstream `session.reload()` and is an *activation trigger*, not a new trust decision; the mid-turn guard; capabilities on the approval sheet are **UX transparency**, not enforcement (the pin already records and the loader already enforces them). Note provenance labeling is deferred to Phase 4b. Do not call either feature a security control.

- [ ] **Step 3: Update the spec status note** — mark §11 `/reload` + §17.1 phase-4 capabilities-on-sheet as delivered (following upstream `session.reload()`); note provenance labeling (§9) deferred to Phase 4b.

- [ ] **Step 4: Full verification** — capture real output: `npm run build`; `npm test` (counts; the `net-fetch-host-api` timeout is a known flake — confirm in isolation if it appears); `cd src-tauri && cargo test && cargo check` (unchanged — no Rust edits). Note `npm run test:android` run/BLOCKED per Task 7.

- [ ] **Step 5: Commit + push**

```bash
git add docs/architecture/slash-commands.md docs/architecture/security.md docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md
git commit -m "Document /reload activation + capabilities-on-sheet (Phase 4)"
git push -u origin claude/extension-authoring-phase-4-reload
```

---

## Self-Review notes

- **Upstream fidelity (user directive):** reload uses upstream `AgentSession.reload({ beforeSessionStart })` verbatim (Task 3), the exact call `handleReloadCommand` makes. The only PiDroid-specific work is making `OPFSResourceLoader.reload()` non-empty (Task 2 — upstream's Node loader re-reads; ours must too), the worker-side idle guard, the renderer re-sync (`syncRenderers`/`materializeFromHistory` — PiDroid's analog of the TUI's own post-reload UI refresh), and re-emitting loader errors. No bespoke `switchSession`/`newSession` reload path.
- **Spec coverage (§ Phase-4 slice):** `/reload` with mid-turn guard (Tasks 3–4, §11/§17.5/§17.7) ✓; loud per-extension refusal surfacing (Task 3, §17.6) ✓; capabilities on the install sheet (Task 5, §17.1) ✓. Provenance (§9) **deferred to Phase 4b** per user decision — called out in Global Constraints + Task 8.
- **No Rust changes:** the sheet is display-only; the pin (Phase 2) already records + the loader already enforces capabilities. Task 8 Step 4 runs `cargo test`/`check` only to confirm nothing drifted.
- **Ordering invariant preserved:** Task 5 moves only the manifest *parse* before approval; `recordExtensionPin` stays after `ensureApproved` (Task 5 Step 6 + the Step 7 order guard). The user can never approve-then-pin unapproved content.
- **Idle guard uses the right signal:** `currentSession.isIdle` (worker-side), the documented superset of upstream's `isStreaming || isCompacting` — covers retry/auto-compaction/queued continuations.
- **Reload actually re-reads:** Task 2 closes the no-op `reload()` gap; without it, upstream's in-place runner swap would rebuild from the stale cached extension list and `/reload` would appear to do nothing. The Task-2 test (add a bundle → reload → it appears) is the load-bearing check.
- **Type/name consistency:** `ReloadExtensionsResult` ↔ client `reloadExtensions()` ↔ worker `ackResult` ↔ ChatView dispatch; `capabilities?: string[]` ↔ `RequestPlatformApprovalParams` ↔ `withApproval` ↔ `ensureApproved` ↔ `ApprovalSheet` prop; `SlashCommandAction` `reload_extensions` ↔ router branch ↔ ChatView case; `_lastCwd` set in `loadExtensionsAsync`, read in `reload()`.
- **Android mandatory** (Task 7) because Tasks 2, 3 & 5 touch `src/agent/**` (loader, worker command handler, layer dispatcher).
