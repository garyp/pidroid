# Checklist Renderer + Interactive Custom-Entry Mechanism — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the first built-in custom-message renderer (`checklist`) plus a generic cross-thread interactivity mechanism that lets extension-emitted custom entries route taps back to the extension. Validates option E from the PRD for one concrete use case and establishes the wire protocol for any future interactive custom-entry types.

**Architecture:** PiDroid main thread holds a registry of React renderers keyed by customType. Extensions emit `pi.appendEntry("checklist", data)` from inside the worker; data carries a `handlerSubKey` for interactive entries. A new per-extension `pi` wrapper (injected when `OPFSResourceLoader` constructs each factory) auto-tags emitted payloads with the extension's name in a reserved `__pidroidExt` field, and adds a new `pi.onCustomEntryAction(fn)` method that registers a handler in a module-scoped dispatcher map. A new `custom_entry_action` Pi RPC command (main → worker, fire-and-forget) round-trips taps to the registered handler. The handler mutates state and re-emits a new `appendEntry`, so the chat history sees a new snapshot per change.

**Tech Stack:** TypeScript, React 19, Vite, Vitest (Node env), Playwright (real React + mock Tauri IPC), Tauri 2.x Android WebView. Pi RPC over MessageChannel. OPFS-backed SessionManager. pi-coding-agent extension runner.

**Spec:** [`docs/superpowers/specs/2026-05-25-checklist-renderer-design.md`](../specs/2026-05-25-checklist-renderer-design.md)

**File map (created in this plan):**

NEW files:
- `src/agent/extension-host.ts` — `wrapPiForExtension`, `dispatchCustomEntryAction`, dispatcher map
- `src/ui/renderers/Checklist.tsx` — React renderer for `checklist` customType
- `src/ui/renderers/builtins.ts` — module that registers built-in renderers at import time
- `src/extensions-default/sample-checklist.ts` — aspirational TS source for the sample interactive extension
- `tests/extension-host.test.ts`
- `tests/checklist.test.tsx`
- `tests/pi-rpc-custom-entry-action.test.ts`
- `tests/sample-checklist.test.ts`
- `tests/e2e/checklist-interactive.spec.ts`
- `tests/e2e/checklist-readonly.spec.ts`
- `tests/e2e/checklist-reload-journey.spec.ts`
- `tests/android/checklist-interactive.spec.ts`

MODIFIED files:
- `src/pi-rpc/types.ts` — add `custom_entry_action` variant to `PiRpcCommand`
- `src/pi-rpc/client.ts` — add `sendCustomEntryAction` helper (fire-and-forget)
- `src/agent/pi-rpc-server.ts` — handle inbound `custom_entry_action`
- `src/agent/opfs-resource-loader.ts` — wrap each factory's `pi` before `loadExtensionFromFactory`
- `src/agent/worker.ts` — modify todo CJS bundle; add sample-checklist CJS bundle; register sample-checklist in `writeSystemApprovals`
- `src/extensions-default/todo.ts` — emit read-only `checklist` `appendEntry` on state-changing actions
- `src/extensions-default/index.ts` — export `sampleChecklistFactory`
- `src/App.tsx` — import `src/ui/renderers/builtins.ts` for side effect at boot
- `tests/todo.test.ts` — extend with new `appendEntry` assertions

---

### Task 1: Add `custom_entry_action` wire type

**Files:**
- Modify: `src/pi-rpc/types.ts:131` (end of `PiRpcCommand` union)
- Test: `tests/pi-rpc-custom-entry-action.test.ts`

This task adds the new wire variant. It's fire-and-forget — the server receives it, dispatches, and does not respond. (The `id` field is required by the discriminated union but unused.)

- [ ] **Step 1: Write the failing wire-shape test**

Create `tests/pi-rpc-custom-entry-action.test.ts`:

```ts
/**
 * Wire-shape test for the custom_entry_action Pi RPC command.
 * This is a typed main→worker fire-and-forget command — the server
 * dispatches it to extension-host's dispatcher map and does not reply.
 */
import { describe, expect, it } from "vitest";
import type { PiRpcCommand } from "../src/pi-rpc/types";

describe("PiRpcCommand: custom_entry_action", () => {
  it("accepts a structurally valid custom_entry_action command", () => {
    const cmd: PiRpcCommand = {
      id: "cmd-1",
      type: "custom_entry_action",
      entryId: "entry-42",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    };
    expect(cmd.type).toBe("custom_entry_action");
    expect(cmd.extensionName).toBe("sample-checklist");
  });

  it("survives structured clone (postMessage compatibility)", () => {
    const cmd: PiRpcCommand = {
      id: "cmd-2",
      type: "custom_entry_action",
      entryId: "entry-7",
      extensionName: "todo",
      handlerSubKey: "groceries",
      action: "toggle",
      payload: { itemId: "x-1" },
    };
    const cloned = structuredClone(cmd);
    expect(cloned).toEqual(cmd);
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/pi-rpc-custom-entry-action.test.ts`
Expected: FAIL with TypeScript error / compile error — `custom_entry_action` is not a known member of `PiRpcCommand`.

- [ ] **Step 3: Add the wire variant**

Modify `src/pi-rpc/types.ts`. Find the line containing `| { id: string; type: "get_provider_api_key"; provider: string };` (currently line 131 — the last member of the `PiRpcCommand` union, ending with `;`). Replace that line with:

```ts
  | { id: string; type: "get_provider_api_key"; provider: string }
  // Fire-and-forget main→worker event: user tapped an interactive element
  // (e.g. checkbox) in a custom message entry rendered by a PiDroid built-in
  // renderer. The server dispatches this to the registered extension handler
  // via extension-host's dispatcher map; no response is sent. The `id` field
  // is required by the discriminated union shape but unused — the client
  // does not await a reply.
  | {
      id: string;
      type: "custom_entry_action";
      entryId: string;
      extensionName: string;
      handlerSubKey: string;
      action: string;
      payload: unknown;
    };
```

- [ ] **Step 4: Run test to verify it passes**

Run: `npx vitest run tests/pi-rpc-custom-entry-action.test.ts`
Expected: PASS, 2 tests.

- [ ] **Step 5: Commit**

```bash
git add src/pi-rpc/types.ts tests/pi-rpc-custom-entry-action.test.ts
git commit -m "$(cat <<'EOF'
feat(pi-rpc): add custom_entry_action command variant

Fire-and-forget main→worker command for user taps on interactive
custom-message entries (e.g. checkboxes in checklist). The server
dispatches via extension-host; no response is sent.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 2: Build `extension-host.ts` — wrapPiForExtension + dispatcher

**Files:**
- Create: `src/agent/extension-host.ts`
- Test: `tests/extension-host.test.ts`

This task adds the worker-side scaffolding: the per-extension `pi` wrapper and the dispatcher map that routes incoming `custom_entry_action` events to the registered handler.

- [ ] **Step 1: Write the failing tests**

Create `tests/extension-host.test.ts`:

```ts
/**
 * Unit tests for extension-host.ts.
 *
 * Covers:
 * - wrapPiForExtension auto-tags __pidroidExt when handlerSubKey is set
 * - wrapPiForExtension overwrites any extension-set __pidroidExt value
 * - pass-through of methods we don't override
 * - pi.onCustomEntryAction registration scoped by extension name
 * - last-write-wins on re-registration with console.warn
 * - dispatcher routes to right handler
 * - unknown extension drops with warn
 * - handler throw doesn't crash dispatcher
 * - registerMessageRenderer becomes a warning-only no-op
 * - scoping isolation: same subKey under different extension names
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import {
  wrapPiForExtension,
  dispatchCustomEntryAction,
  _resetForTests,
} from "../src/agent/extension-host";

function makeRawPi() {
  return {
    appendEntry: vi.fn((customType: string, data?: unknown) => `entry-${customType}`),
    registerMessageRenderer: vi.fn(),
    on: vi.fn(),
    registerTool: vi.fn(),
    registerCommand: vi.fn(),
    // arbitrary other method to verify pass-through
    someOther: vi.fn().mockReturnValue("pass-through-ok"),
  };
}

describe("extension-host: wrapPiForExtension", () => {
  beforeEach(() => {
    _resetForTests();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });

  it("passes non-overridden methods through to raw pi", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never);
    (pi as { someOther: () => string }).someOther();
    expect(raw.someOther).toHaveBeenCalled();
  });

  it("auto-tags __pidroidExt when data has handlerSubKey", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("sample-checklist", raw as never);
    pi.appendEntry("checklist", { items: [], handlerSubKey: "list-1" });
    expect(raw.appendEntry).toHaveBeenCalledWith("checklist", {
      items: [],
      handlerSubKey: "list-1",
      __pidroidExt: "sample-checklist",
    });
  });

  it("does NOT tag __pidroidExt when data has no handlerSubKey", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never);
    pi.appendEntry("checklist", { items: [], title: "Todos" });
    expect(raw.appendEntry).toHaveBeenCalledWith("checklist", {
      items: [],
      title: "Todos",
    });
  });

  it("overwrites any extension-set __pidroidExt value silently", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("sample-checklist", raw as never);
    pi.appendEntry("checklist", {
      items: [],
      handlerSubKey: "list-1",
      __pidroidExt: "i-am-pretending-to-be-someone-else",
    });
    expect(raw.appendEntry).toHaveBeenCalledWith("checklist", {
      items: [],
      handlerSubKey: "list-1",
      __pidroidExt: "sample-checklist",
    });
  });

  it("leaves non-object data untouched (no __pidroidExt injection)", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never);
    pi.appendEntry("note", "just a string");
    expect(raw.appendEntry).toHaveBeenCalledWith("note", "just a string");
  });

  it("records onCustomEntryAction handler keyed by extension name", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("sample-checklist", raw as never);
    const handler = vi.fn();
    (pi as { onCustomEntryAction: (h: typeof handler) => void }).onCustomEntryAction(handler);
    dispatchCustomEntryAction("sample-checklist", {
      subKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-1",
    });
    expect(handler).toHaveBeenCalledWith({
      subKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-1",
    });
  });

  it("warns and replaces on re-registration (last-write-wins)", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("ext-a", raw as never);
    const h1 = vi.fn();
    const h2 = vi.fn();
    (pi as { onCustomEntryAction: (h: typeof h1) => void }).onCustomEntryAction(h1);
    (pi as { onCustomEntryAction: (h: typeof h2) => void }).onCustomEntryAction(h2);
    expect(console.warn).toHaveBeenCalledWith(
      expect.stringContaining("ext-a"),
    );
    dispatchCustomEntryAction("ext-a", {
      subKey: "x",
      action: "toggle",
      payload: null,
      entryId: "e-1",
    });
    expect(h1).not.toHaveBeenCalled();
    expect(h2).toHaveBeenCalled();
  });

  it("drops + warns when dispatching to an unknown extension", () => {
    dispatchCustomEntryAction("never-registered", {
      subKey: "x",
      action: "toggle",
      payload: null,
      entryId: "e-1",
    });
    expect(console.warn).toHaveBeenCalledWith(
      expect.stringContaining("never-registered"),
    );
  });

  it("does not crash when the handler throws", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("ext-b", raw as never);
    (pi as { onCustomEntryAction: (h: () => void) => void }).onCustomEntryAction(() => {
      throw new Error("boom");
    });
    expect(() =>
      dispatchCustomEntryAction("ext-b", {
        subKey: "x",
        action: "toggle",
        payload: null,
        entryId: "e-1",
      }),
    ).not.toThrow();
  });

  it("scoping isolation: same subKey under different extension names routes correctly", () => {
    const rawA = makeRawPi();
    const rawB = makeRawPi();
    const piA = wrapPiForExtension("ext-a", rawA as never);
    const piB = wrapPiForExtension("ext-b", rawB as never);
    const handlerA = vi.fn();
    const handlerB = vi.fn();
    (piA as { onCustomEntryAction: (h: typeof handlerA) => void }).onCustomEntryAction(handlerA);
    (piB as { onCustomEntryAction: (h: typeof handlerB) => void }).onCustomEntryAction(handlerB);

    dispatchCustomEntryAction("ext-a", {
      subKey: "shared-name",
      action: "toggle",
      payload: null,
      entryId: "e-1",
    });
    dispatchCustomEntryAction("ext-b", {
      subKey: "shared-name",
      action: "toggle",
      payload: null,
      entryId: "e-2",
    });

    expect(handlerA).toHaveBeenCalledTimes(1);
    expect(handlerB).toHaveBeenCalledTimes(1);
    expect(handlerA.mock.calls[0][0].entryId).toBe("e-1");
    expect(handlerB.mock.calls[0][0].entryId).toBe("e-2");
  });

  it("registerMessageRenderer becomes a warning-only no-op", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("legacy-ext", raw as never);
    pi.registerMessageRenderer("widget", () => null);
    expect(raw.registerMessageRenderer).not.toHaveBeenCalled();
    expect(console.warn).toHaveBeenCalledWith(
      expect.stringContaining("legacy-ext"),
    );
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/extension-host.test.ts`
Expected: FAIL with "Cannot find module '../src/agent/extension-host'".

- [ ] **Step 3: Write the minimal implementation**

Create `src/agent/extension-host.ts`:

```ts
/**
 * extension-host.ts — per-extension `pi` wrapper for the custom-entry
 * interactivity mechanism.
 *
 * Two responsibilities:
 *   1. Auto-tag `data.__pidroidExt = <extensionName>` on `pi.appendEntry`
 *      payloads that declare a `handlerSubKey`. This lets the main-side
 *      renderer know which extension owns an interactive entry when a tap
 *      eventually rounds-trips back.
 *   2. Provide `pi.onCustomEntryAction(fn)` — a per-extension handler
 *      registration recorded in a module-scoped dispatcher map. The
 *      pi-rpc-server calls `dispatchCustomEntryAction(extensionName, event)`
 *      on incoming taps; that looks up the handler keyed by extension name.
 *
 * Also overrides `pi.registerMessageRenderer` to a warning-only no-op,
 * because PiDroid uses main-thread built-in renderers (see the
 * "Compatibility with upstream Pi" section of the design spec).
 *
 * `__pidroidExt` is a reserved field name on appendEntry payloads. Any
 * extension-set value is overwritten by the wrapper without warning.
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

export interface CustomEntryActionEvent {
  subKey: string;
  action: string;
  payload: unknown;
  entryId: string;
}

export type CustomEntryActionHandler = (event: CustomEntryActionEvent) => void;

const handlers = new Map<string, CustomEntryActionHandler>();

/**
 * Wrap a raw `pi` (from pi-coding-agent's ExtensionRunner) with PiDroid's
 * extension-name-aware augmentations. Returns a shallow clone with two
 * methods overridden and one added.
 */
export function wrapPiForExtension(extensionName: string, raw: ExtensionAPI): ExtensionAPI {
  const wrapped = Object.create(Object.getPrototypeOf(raw)) as Record<string, unknown>;
  // Copy own + inherited enumerable methods so we get pass-through for free.
  for (const key in raw) {
    wrapped[key] = (raw as unknown as Record<string, unknown>)[key];
  }

  const rawAppendEntry = raw.appendEntry.bind(raw);
  wrapped["appendEntry"] = (customType: string, data?: unknown): string => {
    if (
      data !== null &&
      typeof data === "object" &&
      "handlerSubKey" in (data as object) &&
      (data as { handlerSubKey?: unknown }).handlerSubKey !== undefined
    ) {
      const tagged = { ...(data as object), __pidroidExt: extensionName };
      return rawAppendEntry(customType, tagged);
    }
    return rawAppendEntry(customType, data);
  };

  wrapped["onCustomEntryAction"] = (handler: CustomEntryActionHandler): void => {
    if (handlers.has(extensionName)) {
      console.warn(
        `[pidroid] extension '${extensionName}' re-registered onCustomEntryAction; replacing previous handler (last-write-wins).`,
      );
    }
    handlers.set(extensionName, handler);
  };

  wrapped["registerMessageRenderer"] = (customType: string, _renderer: unknown): void => {
    console.warn(
      `[pidroid] pi.registerMessageRenderer is a no-op in PiDroid (extension '${extensionName}', customType '${customType}'). PiDroid uses built-in main-thread renderers; see the Compatibility section of the checklist design spec.`,
    );
  };

  return wrapped as unknown as ExtensionAPI;
}

/**
 * Dispatch a user tap (received via Pi RPC custom_entry_action) to the
 * extension's registered handler. Drops with a warning if no handler is
 * registered for that extension name. Catches handler exceptions so the
 * dispatcher doesn't crash the worker.
 */
export function dispatchCustomEntryAction(
  extensionName: string,
  event: CustomEntryActionEvent,
): void {
  const handler = handlers.get(extensionName);
  if (!handler) {
    console.warn(
      `[pidroid] no custom_entry_action handler for extension '${extensionName}' (subKey='${event.subKey}', action='${event.action}'). Dropping.`,
    );
    return;
  }
  try {
    handler(event);
  } catch (err) {
    console.error(
      `[pidroid] custom_entry_action handler for extension '${extensionName}' threw:`,
      err,
    );
  }
}

/** Test-only: clear the dispatcher map. Not exported in production callers. */
export function _resetForTests(): void {
  handlers.clear();
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `npx vitest run tests/extension-host.test.ts`
Expected: PASS, all 11 tests.

- [ ] **Step 5: Commit**

```bash
git add src/agent/extension-host.ts tests/extension-host.test.ts
git commit -m "$(cat <<'EOF'
feat(agent): add per-extension pi wrapper for custom-entry interactivity

extension-host.ts provides wrapPiForExtension (auto-tags __pidroidExt and
adds pi.onCustomEntryAction) plus dispatchCustomEntryAction for routing
taps from the main thread to the extension's registered handler.

Handlers are keyed by extension name; scoping isolation prevents two
extensions from colliding on the same subKey.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 3: Wire `custom_entry_action` dispatch into pi-rpc-server

**Files:**
- Modify: `src/agent/pi-rpc-server.ts` (the command-handling switch in `port.onmessage`)
- Test: `tests/pi-rpc-custom-entry-action.test.ts` (extend with dispatch test)

The server already has a command-handling switch on `cmd.type`. We add a case for `custom_entry_action` that calls `dispatchCustomEntryAction` from extension-host and does not send a response.

- [ ] **Step 1: Add the dispatch test**

Append to `tests/pi-rpc-custom-entry-action.test.ts`:

```ts
import { vi } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { wrapPiForExtension, _resetForTests } from "../src/agent/extension-host";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

// node-fs stub mock — required because pi-rpc-server transitively pulls in
// the node-fs stub at module-load time for its OPFS interactions.
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

function flushMicrotasks(): Promise<void> {
  return new Promise<void>((resolve) => queueMicrotask(resolve));
}

function makeFakeSessionManager() {
  return {
    getLeafId: vi.fn().mockReturnValue("leaf-1"),
    getSessionDir: vi.fn().mockReturnValue("/sessions"),
    appendCustomEntry: vi.fn().mockImplementation((_customType: string, _data?: unknown) => "entry-x"),
  } as any;
}

function makeFakeSession() {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    messages: [],
    sessionManager: makeFakeSessionManager(),
    subscribe: vi.fn().mockReturnValue(() => {}),
    prompt: vi.fn().mockResolvedValue(undefined),
    abort: vi.fn().mockResolvedValue(undefined),
    setModel: vi.fn().mockResolvedValue(undefined),
    setSessionName: vi.fn(),
    compact: vi.fn().mockResolvedValue({ summary: "compacted" }),
    setAutoCompactionEnabled: vi.fn(),
    steer: vi.fn().mockResolvedValue(undefined),
    followUp: vi.fn().mockResolvedValue(undefined),
    clearQueue: vi.fn().mockReturnValue({ steering: [], followUp: [] }),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn().mockResolvedValue(undefined),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({ sessionId: "sess-001", totalMessages: 0 }),
    exportToJsonl: vi.fn().mockReturnValue("/sessions/export.jsonl"),
    exportToHtml: vi.fn().mockResolvedValue("/sessions/export.html"),
    modelRegistry: { getAvailable: vi.fn().mockReturnValue([]) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
    settingsManager: {
      getDefaultModel: vi.fn().mockReturnValue("claude-opus"),
      getDefaultProvider: vi.fn().mockReturnValue("anthropic"),
      getDefaultThinkingLevel: vi.fn().mockReturnValue("medium"),
      getCompactionEnabled: vi.fn().mockReturnValue(true),
      getRetryEnabled: vi.fn().mockReturnValue(false),
    },
  } as any;
}

function makeFakeRuntime(session: any) {
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

describe("pi-rpc-server: custom_entry_action dispatch", () => {
  beforeEach(() => {
    _resetForTests();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });

  it("dispatches a custom_entry_action command to the registered handler", async () => {
    const { port1: serverPort, port2: clientPort } = createInMemoryChannel();
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);

    createPiRpcServer({ port: serverPort, runtime });
    await flushMicrotasks();

    // Register a handler via the wrapper so the dispatcher map is populated.
    const fakeRawPi = {
      appendEntry: vi.fn(),
      registerMessageRenderer: vi.fn(),
      on: vi.fn(),
      registerTool: vi.fn(),
      registerCommand: vi.fn(),
    } as any;
    const pi = wrapPiForExtension("sample-checklist", fakeRawPi);
    const handler = vi.fn();
    (pi as { onCustomEntryAction: (h: typeof handler) => void }).onCustomEntryAction(handler);

    // Simulate the client sending a custom_entry_action.
    clientPort.postMessage({
      id: "cmd-1",
      type: "custom_entry_action",
      entryId: "entry-42",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    });

    await flushMicrotasks();

    expect(handler).toHaveBeenCalledWith({
      subKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-42",
    });
  });
});
```

- [ ] **Step 2: Run test to verify the dispatch test fails**

Run: `npx vitest run tests/pi-rpc-custom-entry-action.test.ts -t "dispatches a custom_entry_action"`
Expected: FAIL — handler not called (server doesn't yet know about this command type).

- [ ] **Step 3: Add the server-side dispatch**

Modify `src/agent/pi-rpc-server.ts`. At the top of the file, add the new import (after the existing pi-rpc/types import block around line 30):

```ts
import { dispatchCustomEntryAction } from "./extension-host";
```

Then find the `port.onmessage = ({ data }) => { ... }` block in `createPiRpcServer` (search for `port.onmessage` to locate). Inside the switch that handles `cmd.type`, add this case before the `default:` branch:

```ts
      case "custom_entry_action": {
        // Fire-and-forget: dispatch to the registered extension handler and
        // do not send a response. The client does not await.
        dispatchCustomEntryAction(cmd.extensionName, {
          subKey: cmd.handlerSubKey,
          action: cmd.action,
          payload: cmd.payload,
          entryId: cmd.entryId,
        });
        break;
      }
```

(If you can't find an existing switch on `cmd.type`, read `src/agent/pi-rpc-server.ts` to locate the command-handling section — there's a long if/switch chain that handles `prompt`, `abort`, `new_session`, etc. Add the new case at the same level.)

- [ ] **Step 4: Run test to verify it passes**

Run: `npx vitest run tests/pi-rpc-custom-entry-action.test.ts`
Expected: PASS, 3 tests total.

- [ ] **Step 5: Commit**

```bash
git add src/agent/pi-rpc-server.ts tests/pi-rpc-custom-entry-action.test.ts
git commit -m "$(cat <<'EOF'
feat(pi-rpc-server): dispatch custom_entry_action to extension-host

Server receives the new fire-and-forget command and routes it through
extension-host's dispatcher map. No response is sent.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 4: Add `sendCustomEntryAction` helper to PiRpcClient

**Files:**
- Modify: `src/pi-rpc/client.ts` (add helper method near the other `send*` methods)

The Checklist renderer needs a typed way to fire-and-forget this command without going through `send()` (which awaits a response). We add a small dedicated helper.

- [ ] **Step 1: Write the failing test**

Append a new file `tests/pi-rpc-client-send-action.test.ts`:

```ts
/**
 * Verify PiRpcClient.sendCustomEntryAction posts a fire-and-forget command.
 */
import { describe, expect, it, vi } from "vitest";
import { PiRpcClient } from "../src/pi-rpc/client";

function makeFakePort() {
  const posted: unknown[] = [];
  return {
    posted,
    port: {
      postMessage: vi.fn((data: unknown) => { posted.push(data); }),
      onmessage: null as unknown,
    },
  };
}

describe("PiRpcClient.sendCustomEntryAction", () => {
  it("posts the command without awaiting a response", () => {
    const { posted, port } = makeFakePort();
    const client = new PiRpcClient(port as never);
    // Force worker-ready so the command is sent immediately instead of queued.
    (client as { workerReady: boolean }).workerReady = true;

    client.sendCustomEntryAction({
      entryId: "e-1",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    });

    expect(posted).toHaveLength(1);
    expect(posted[0]).toMatchObject({
      type: "custom_entry_action",
      entryId: "e-1",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    });
    expect((posted[0] as { id?: string }).id).toMatch(/^cmd-/);
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/pi-rpc-client-send-action.test.ts`
Expected: FAIL — `sendCustomEntryAction` is not a method on PiRpcClient.

- [ ] **Step 3: Add the helper to PiRpcClient**

Modify `src/pi-rpc/client.ts`. Find the `postCommand` private method (around line 105) so you understand the fire-vs-await split. Then near the bottom of the class (before the final `}`), add the helper method:

```ts
  /**
   * Fire a `custom_entry_action` command to the worker. The user tapped
   * an interactive element (e.g. checkbox) in a custom-message entry; the
   * worker dispatches to the extension's registered handler. No response
   * is expected — this is fire-and-forget.
   */
  sendCustomEntryAction(params: {
    entryId: string;
    extensionName: string;
    handlerSubKey: string;
    action: string;
    payload: unknown;
  }): void {
    const id = `cmd-${this.nextId++}`;
    this.postCommand({
      id,
      type: "custom_entry_action",
      entryId: params.entryId,
      extensionName: params.extensionName,
      handlerSubKey: params.handlerSubKey,
      action: params.action,
      payload: params.payload,
    } as PiRpcCommand);
  }
```

- [ ] **Step 4: Run test to verify it passes**

Run: `npx vitest run tests/pi-rpc-client-send-action.test.ts`
Expected: PASS, 1 test.

- [ ] **Step 5: Commit**

```bash
git add src/pi-rpc/client.ts tests/pi-rpc-client-send-action.test.ts
git commit -m "$(cat <<'EOF'
feat(pi-rpc): add PiRpcClient.sendCustomEntryAction helper

Fire-and-forget client helper for the new custom_entry_action wire
command. The Checklist renderer calls this on tap.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 5: Wire wrapPiForExtension into OPFSResourceLoader

**Files:**
- Modify: `src/agent/opfs-resource-loader.ts`
- Test: extend `tests/extension-host.test.ts` with an integration assertion

The loader currently calls `loadExtensionFromFactory(factory, ...)` with the raw factory. We wrap the factory so that when pi-coding-agent's runner later calls `factory(rawPi)`, the factory receives a PiDroid-wrapped `pi` instead.

- [ ] **Step 1: Write the failing test**

Append to `tests/extension-host.test.ts` (inside the existing describe block, or in a new describe block at the bottom):

```ts
describe("extension-host: loader integration shape", () => {
  it("a factory wrapped at load time receives a PiDroid-augmented pi", () => {
    // Simulate what OPFSResourceLoader does: take a user-supplied factory,
    // wrap it so that when it's invoked with a raw pi, it gets the wrapped pi.
    const raw = {
      appendEntry: vi.fn((_t: string, _d?: unknown) => "entry-x"),
      registerMessageRenderer: vi.fn(),
      on: vi.fn(),
      registerTool: vi.fn(),
      registerCommand: vi.fn(),
    } as any;
    const userFactory = vi.fn((pi: any) => {
      pi.appendEntry("checklist", { items: [], handlerSubKey: "list-1" });
      expect(typeof pi.onCustomEntryAction).toBe("function");
    });
    const wrappedFactory = (rawPi: any): void => {
      const pi = wrapPiForExtension("my-ext", rawPi);
      userFactory(pi);
    };
    wrappedFactory(raw);
    expect(raw.appendEntry).toHaveBeenCalledWith("checklist", {
      items: [],
      handlerSubKey: "list-1",
      __pidroidExt: "my-ext",
    });
  });
});
```

- [ ] **Step 2: Run test to verify it passes (and the integration shape is clear)**

Run: `npx vitest run tests/extension-host.test.ts`
Expected: PASS, all tests including the new integration shape test.

(The test uses `wrapPiForExtension` directly to document the shape of what the loader will do. The actual loader change is the next step.)

- [ ] **Step 3: Modify OPFSResourceLoader to wrap factories**

In `src/agent/opfs-resource-loader.ts`, add this import near the top with the other imports:

```ts
import { wrapPiForExtension } from "./extension-host";
```

Find the `loadExtensionsAsync` method, specifically the line where `loadExtensionFromFactory` is called (around line 118). The current code:

```ts
        const ext = await (loadExtensionFromFactory as any)(factory, cwd, noopBus, runtime, extensionPath);
```

Replace it with:

```ts
        // Wrap the factory so that pi-coding-agent's runner calls into a
        // PiDroid-augmented `pi` (adds onCustomEntryAction; auto-tags
        // appendEntry payloads with __pidroidExt). Extension name is derived
        // from the bundle filename without the .js extension.
        const extensionName = entry.replace(/\.js$/, "");
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        const wrappedFactory: ExtensionFactory = (rawPi: any) => factory(wrapPiForExtension(extensionName, rawPi));
        const ext = await (loadExtensionFromFactory as any)(wrappedFactory, cwd, noopBus, runtime, extensionPath);
```

- [ ] **Step 4: Run the full unit suite to verify nothing regresses**

Run: `npm test`
Expected: PASS, all existing tests still green plus the new ones.

- [ ] **Step 5: Commit**

```bash
git add src/agent/opfs-resource-loader.ts tests/extension-host.test.ts
git commit -m "$(cat <<'EOF'
feat(loader): wrap each factory's pi with PiDroid-augmented pi at load time

OPFSResourceLoader now wraps each extension factory so that the runner
invokes it with a per-extension wrapped pi (adds onCustomEntryAction,
auto-tags appendEntry payloads with __pidroidExt). Extension name is
the bundle filename without the .js suffix.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 6: Build the `<Checklist>` React renderer

**Files:**
- Create: `src/ui/renderers/Checklist.tsx`
- Test: `tests/checklist.test.tsx`

Pure presentational React component for the `checklist` customType. Renders items with checkboxes, gated interactivity, theme tokens.

- [ ] **Step 1: Write the failing tests**

Create `tests/checklist.test.tsx`:

```tsx
/**
 * Unit tests for <Checklist>.
 * Covers: rendering, count badge, strikethrough, interactivity gating,
 * tap behavior, malformed-data fallback.
 */
import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { Checklist } from "../src/ui/renderers/Checklist";

// We test the tap path by injecting a mock client setter; the real client
// lookup happens through a small module-level holder so renderers don't
// need to thread a prop through CustomMessage.
import { setRpcClientForRenderers } from "../src/ui/renderers/rpc-client-holder";

describe("<Checklist>", () => {
  it("renders all items with text and checkbox", () => {
    render(
      <Checklist
        entryId="e-1"
        items={[
          { id: 1, text: "buy milk", done: false },
          { id: 2, text: "walk dog", done: true },
        ]}
      />,
    );
    expect(screen.getByText("buy milk")).toBeTruthy();
    expect(screen.getByText("walk dog")).toBeTruthy();
    const checkboxes = screen.getAllByRole("checkbox");
    expect(checkboxes).toHaveLength(2);
    expect((checkboxes[0] as HTMLInputElement).checked).toBe(false);
    expect((checkboxes[1] as HTMLInputElement).checked).toBe(true);
  });

  it("shows title and count badge when title is set", () => {
    render(
      <Checklist
        entryId="e-1"
        title="Groceries"
        items={[
          { id: 1, text: "a", done: true },
          { id: 2, text: "b", done: false },
          { id: 3, text: "c", done: true },
        ]}
      />,
    );
    expect(screen.getByText("Groceries")).toBeTruthy();
    expect(screen.getByText("2/3 done")).toBeTruthy();
  });

  it("disables checkboxes when handlerSubKey is missing (read-only)", () => {
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 1, text: "x", done: false }]}
        __pidroidExt="todo"
      />,
    );
    const cb = screen.getByRole("checkbox") as HTMLInputElement;
    expect(cb.disabled).toBe(true);
  });

  it("disables checkboxes when __pidroidExt is missing", () => {
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 1, text: "x", done: false }]}
        handlerSubKey="list-1"
      />,
    );
    const cb = screen.getByRole("checkbox") as HTMLInputElement;
    expect(cb.disabled).toBe(true);
  });

  it("enables checkboxes when both handlerSubKey and __pidroidExt are present", () => {
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 1, text: "x", done: false }]}
        handlerSubKey="list-1"
        __pidroidExt="sample-checklist"
      />,
    );
    const cb = screen.getByRole("checkbox") as HTMLInputElement;
    expect(cb.disabled).toBe(false);
  });

  it("fires sendCustomEntryAction on tap with correct args", () => {
    const sendCustomEntryAction = vi.fn();
    setRpcClientForRenderers({ sendCustomEntryAction } as never);
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 2, text: "x", done: false }]}
        handlerSubKey="list-1"
        __pidroidExt="sample-checklist"
      />,
    );
    fireEvent.click(screen.getByRole("checkbox"));
    expect(sendCustomEntryAction).toHaveBeenCalledWith({
      entryId: "e-1",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    });
    setRpcClientForRenderers(null);
  });

  it("renders empty list with warning row for malformed data (missing items)", () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    render(
      <Checklist
        entryId="e-1"
        items={null as unknown as never}
      />,
    );
    expect(screen.getByText(/checklist data missing items/i)).toBeTruthy();
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/checklist.test.tsx`
Expected: FAIL with "Cannot find module '../src/ui/renderers/Checklist'" and "../src/ui/renderers/rpc-client-holder".

- [ ] **Step 3: Create the rpc-client-holder helper**

The `<Checklist>` needs access to the PiRpcClient instance at tap time, without threading the client as a prop through `<CustomMessage>` (which is data-only). A tiny module-level holder is the cleanest seam.

Create `src/ui/renderers/rpc-client-holder.ts`:

```ts
/**
 * Module-level holder for the PiRpcClient that interactive renderers
 * (e.g. <Checklist>) can call on user input. Set once by App.tsx after
 * the client is constructed; cleared on attach() / teardown.
 *
 * Renderers reach for this holder rather than receiving the client via
 * prop drilling because the customType→React-renderer registry stores
 * functions of `(data) => ReactNode` only — data, not capabilities.
 */
import type { PiRpcClient } from "../../pi-rpc/client";

let client: PiRpcClient | null = null;

export function setRpcClientForRenderers(c: PiRpcClient | null): void {
  client = c;
}

export function getRpcClientForRenderers(): PiRpcClient | null {
  return client;
}
```

- [ ] **Step 4: Create the Checklist component**

Create `src/ui/renderers/Checklist.tsx`:

```tsx
/**
 * Checklist.tsx — built-in renderer for customType "checklist".
 *
 * Renders an array of items, each with a checkbox. Interactivity is gated:
 * the checkbox is enabled only when BOTH handlerSubKey and __pidroidExt are
 * present in the data. On tap, fires a custom_entry_action through the
 * PiRpcClient held by rpc-client-holder; the worker-side extension handler
 * mutates state and emits a new appendEntry.
 *
 * Theme tokens only — no inline colors that fight dark mode.
 */
import { useCallback } from "react";
import { getRpcClientForRenderers } from "./rpc-client-holder";

export interface ChecklistItem {
  id: string | number;
  text: string;
  done: boolean;
}

export interface ChecklistProps {
  entryId: string;
  items: ChecklistItem[];
  title?: string;
  handlerSubKey?: string;
  // Reserved field auto-injected by extension-host's wrapPiForExtension.
  __pidroidExt?: string;
}

export function Checklist(props: ChecklistProps) {
  const { entryId, title, handlerSubKey } = props;
  const extensionName = props.__pidroidExt;
  const interactive = Boolean(handlerSubKey && extensionName);

  // Malformed-data fallback: localized, doesn't fall through to <CustomMessage>'s
  // JSON fallback. Logged once for the extension author's benefit.
  if (!Array.isArray(props.items)) {
    console.warn(
      `[pidroid] <Checklist> received malformed data (items is not an array). entryId=${entryId}`,
    );
    return (
      <div
        className="msg-checklist msg-checklist--malformed"
        style={{
          padding: "8px",
          borderRadius: "4px",
          background: "var(--bg-elevated)",
          color: "var(--fg-muted)",
          fontFamily: "monospace",
          fontSize: "0.85em",
          margin: "4px 0",
        }}
      >
        checklist data missing items array — nothing to render
      </div>
    );
  }

  const items = props.items;
  const doneCount = items.filter((i) => i.done).length;

  const onToggle = useCallback(
    (itemId: string | number) => {
      if (!interactive) return;
      const client = getRpcClientForRenderers();
      if (!client) {
        console.warn(
          "[pidroid] <Checklist> tap with no PiRpcClient registered; dropping.",
        );
        return;
      }
      client.sendCustomEntryAction({
        entryId,
        extensionName: extensionName as string,
        handlerSubKey: handlerSubKey as string,
        action: "toggle",
        payload: { itemId },
      });
    },
    [interactive, entryId, extensionName, handlerSubKey],
  );

  return (
    <div
      className="msg-checklist"
      style={{
        margin: "4px 0",
        padding: "6px 8px",
        borderRadius: "4px",
        background: "var(--bg-elevated)",
        color: "var(--fg)",
      }}
    >
      {(title || items.length > 0) && (
        <div
          className="msg-checklist__header"
          style={{
            display: "flex",
            justifyContent: "space-between",
            fontWeight: 600,
            marginBottom: "4px",
            fontSize: "0.9em",
          }}
        >
          {title && <span>{title}</span>}
          {items.length > 0 && (
            <span style={{ color: "var(--fg-muted)", fontWeight: 400 }}>
              {doneCount}/{items.length} done
            </span>
          )}
        </div>
      )}
      <ul style={{ listStyle: "none", padding: 0, margin: 0 }}>
        {items.map((item) => (
          <li
            key={item.id}
            style={{
              display: "flex",
              alignItems: "center",
              gap: "8px",
              minHeight: "44px",
              padding: "0 4px",
            }}
          >
            <input
              type="checkbox"
              checked={item.done}
              disabled={!interactive}
              onChange={() => onToggle(item.id)}
              style={{ width: "20px", height: "20px" }}
              aria-label={item.text}
            />
            <span
              style={{
                color: item.done ? "var(--fg-muted)" : "var(--fg)",
                textDecoration: item.done ? "line-through" : "none",
              }}
            >
              {item.text}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
```

- [ ] **Step 5: Run test to verify it passes**

Run: `npx vitest run tests/checklist.test.tsx`
Expected: PASS, all 7 tests.

- [ ] **Step 6: Commit**

```bash
git add src/ui/renderers/Checklist.tsx src/ui/renderers/rpc-client-holder.ts tests/checklist.test.tsx
git commit -m "$(cat <<'EOF'
feat(ui): built-in Checklist renderer for the checklist customType

Static-or-interactive checklist React component. Interactivity is gated
on both handlerSubKey and __pidroidExt being present in the data.
Renderer reaches for the PiRpcClient via a module-level holder so the
customType→renderer registry can stay data-only.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 7: Plumb entryId through CustomMessage and the renderer registry

**Files:**
- Modify: `src/ui/message-renderer-registry.ts` — extend `CustomRenderer` signature with `entryId`
- Modify: `src/ui/renderers/CustomMessage.tsx` — accept `entryId` prop and pass to renderer
- Modify: `src/ui/MessageList.tsx` — pass `entry.id` to `<CustomMessage>`
- Test: extend `tests/checklist.test.tsx` with a test-local renderer that captures entryId

The interactive Checklist needs the originating chat entry's id at tap time, but the existing `CustomRenderer` signature is `(data) => ReactNode`. Extend it to `(data, entryId)` and plumb the entry id from MessageList → CustomMessage → registered renderer. Use a small test-local renderer in the test to verify the wiring without needing `builtins.ts` to exist yet.

- [ ] **Step 1: Write the failing test**

Append to `tests/checklist.test.tsx`:

```tsx
import { CustomMessage } from "../src/ui/renderers/CustomMessage";
import { registerMessageRenderer } from "../src/ui/message-renderer-registry";

describe("CustomMessage + renderer registry: entryId plumbing", () => {
  it("passes the chat entry's id as the second arg to registered renderers", () => {
    const captured: { data: unknown; entryId: string }[] = [];
    registerMessageRenderer("test-cap", (data, entryId) => {
      captured.push({ data, entryId });
      return <span>ok</span>;
    });
    render(<CustomMessage entryId="entry-abc" type="test-cap" data={{ x: 1 }} />);
    expect(captured).toHaveLength(1);
    expect(captured[0]).toEqual({ data: { x: 1 }, entryId: "entry-abc" });
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/checklist.test.tsx -t "entryId plumbing"`
Expected: FAIL — `CustomMessage` doesn't accept an `entryId` prop yet, OR the renderer is called with only one arg.

- [ ] **Step 3: Update the renderer registry signature**

Modify `src/ui/message-renderer-registry.ts`. Change the `CustomRenderer` type:

```ts
export type CustomRenderer = (data: unknown, entryId: string) => React.ReactNode;
```

- [ ] **Step 4: Update CustomMessage to accept and pass entryId**

Modify `src/ui/renderers/CustomMessage.tsx`. Replace the `CustomMessageProps` interface and update the function signature + renderer invocation:

```tsx
interface CustomMessageProps {
  entryId: string;
  type: string;
  data: unknown;
}

export function CustomMessage({ entryId, type, data }: CustomMessageProps) {
  const renderer = getMessageRenderer(type);
  if (renderer) {
    return <>{renderer(data, entryId)}</>;
  }
  // (rest of the function body unchanged — fallback handling)
```

(Leave the fallback block — the greyed `[custom: {type}]` + pretty-printed JSON — exactly as it is. Only the props and the renderer call change.)

- [ ] **Step 5: Update MessageList to pass entry.id**

Modify `src/ui/MessageList.tsx`. Find the line:

```ts
    case "custom":
      return <CustomMessage type={entry.type} data={entry.data} />;
```

Replace with:

```ts
    case "custom":
      return <CustomMessage entryId={entry.id} type={entry.type} data={entry.data} />;
```

- [ ] **Step 6: Run test to verify it passes**

Run: `npx vitest run tests/checklist.test.tsx`
Expected: PASS, all tests including the new entryId plumbing test.

Also run the full unit suite to verify no regression:

Run: `npm test`
Expected: PASS, all existing tests still green.

- [ ] **Step 7: Commit**

```bash
git add src/ui/message-renderer-registry.ts src/ui/renderers/CustomMessage.tsx src/ui/MessageList.tsx tests/checklist.test.tsx
git commit -m "$(cat <<'EOF'
feat(ui): plumb chat entry id through CustomMessage to renderers

Extend CustomRenderer signature to (data, entryId). MessageList passes
entry.id; CustomMessage forwards it. Interactive renderers (e.g.
Checklist) need this to correlate user actions with the originating
entry in the worker.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 8: Register the Checklist renderer at app boot

**Files:**
- Create: `src/ui/renderers/builtins.ts`
- Modify: `src/App.tsx` (side-effect import + wire the client holder)
- Test: extend `tests/checklist.test.tsx` with a full CustomMessage→Checklist integration test

Now that the renderer-registry signature accepts entryId (Task 7), create `builtins.ts` as a clean one-shot module that registers `Checklist` for the `"checklist"` customType. Wire the import in App.tsx for its side effect; also set/clear `rpc-client-holder` so interactive renderers can dispatch.

- [ ] **Step 1: Write the failing integration test**

Append to `tests/checklist.test.tsx`:

```tsx
import "../src/ui/renderers/builtins"; // side-effect: registers "checklist"

describe("CustomMessage + Checklist (registered) integration", () => {
  it("renders interactive checklist via the registered renderer and routes taps", () => {
    const sendCustomEntryAction = vi.fn();
    setRpcClientForRenderers({ sendCustomEntryAction } as never);
    render(
      <CustomMessage
        entryId="entry-xyz"
        type="checklist"
        data={{
          items: [{ id: 1, text: "a", done: false }],
          handlerSubKey: "list-1",
          __pidroidExt: "sample-checklist",
        }}
      />,
    );
    fireEvent.click(screen.getByRole("checkbox"));
    expect(sendCustomEntryAction).toHaveBeenCalledWith({
      entryId: "entry-xyz",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 1 },
    });
    setRpcClientForRenderers(null);
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/checklist.test.tsx -t "registered renderer"`
Expected: FAIL — `Cannot find module '../src/ui/renderers/builtins'`, OR the CustomMessage falls through to the fallback (no renderer registered for "checklist").

- [ ] **Step 3: Create the registration module**

Create `src/ui/renderers/builtins.ts`:

```tsx
/**
 * builtins.ts — registers all built-in custom-message renderers.
 *
 * Imported once from App.tsx for side effect. Adding a new built-in
 * renderer = add an import + a registerMessageRenderer call here.
 */
import { registerMessageRenderer } from "../message-renderer-registry";
import { Checklist, type ChecklistProps } from "./Checklist";

registerMessageRenderer("checklist", (data, entryId) => {
  const d = (data ?? {}) as Omit<ChecklistProps, "entryId">;
  return <Checklist {...d} entryId={entryId} />;
});
```

- [ ] **Step 4: Wire builtins + rpc-client-holder into App.tsx**

In `src/App.tsx`, add these imports at the top with the existing imports:

```ts
// Side-effect import: registers the built-in custom-message renderers
// (e.g. checklist) into the renderer registry at app boot.
import "./ui/renderers/builtins";
import { setRpcClientForRenderers } from "./ui/renderers/rpc-client-holder";
```

Find the place where `new PiRpcClient(...)` is constructed (search for `new PiRpcClient`). Just after the assignment (e.g. `setClient(newClient);` or wherever `client` is stored), add:

```ts
setRpcClientForRenderers(newClient);
```

(`newClient` is whatever local variable holds the new instance — read the surrounding code and adapt to the actual variable name.)

In the cleanup path (the return value of the effect that constructed the client, or where the client is torn down on tab/component unmount), add:

```ts
setRpcClientForRenderers(null);
```

- [ ] **Step 5: Run test to verify it passes**

Run: `npx vitest run tests/checklist.test.tsx`
Expected: PASS, including the new integration test.

Also run the full unit suite:

Run: `npm test`
Expected: PASS, all existing tests still green.

- [ ] **Step 6: Commit**

```bash
git add src/ui/renderers/builtins.ts src/App.tsx tests/checklist.test.tsx
git commit -m "$(cat <<'EOF'
feat(ui): register Checklist renderer at app boot; wire PiRpcClient holder

builtins.ts side-effects the renderer registration; App.tsx imports
it once and sets/clears the PiRpcClient holder so interactive
renderers can dispatch user actions.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 9: Emit read-only `checklist` entries from the todo extension

**Files:**
- Modify: `src/extensions-default/todo.ts` (TS source — aspirational + unit-test target)
- Modify: `src/agent/worker.ts` (the hand-rolled CJS bundle string for todo)
- Test: extend `tests/todo.test.ts`

After each state-changing action (`add`, `toggle`, `clear`), the todo extension emits a `checklist` `appendEntry` with NO `handlerSubKey` (so checkboxes render disabled). The agent's tool-call block still renders, but a rich checklist also appears in chat history.

- [ ] **Step 1: Write the failing test**

Append to `tests/todo.test.ts`. The existing file already has the `buildPi()` helper that captures registered handlers. Add this describe block to verify the new appendEntry behavior. (You may need to add `appendEntry: vi.fn()` to the `pi` mock — find the `pi = { registerTool: ..., registerCommand: ..., on: ... }` literal and add `appendEntry: vi.fn(),` to it as well.)

```ts
describe("todo: emits checklist custom entry on state-changing actions", () => {
  it("emits checklist entry on add", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("call-1", { action: "add", text: "buy milk" }, undefined, undefined, ctx);
    const calls = (pi.appendEntry as ReturnType<typeof vi.fn>).mock.calls;
    expect(calls).toContainEqual([
      "checklist",
      {
        items: [{ id: 1, text: "buy milk", done: false }],
        title: "Todos",
      },
    ]);
  });

  it("emits checklist entry on toggle", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("call-1", { action: "add", text: "x" }, undefined, undefined, ctx);
    (pi.appendEntry as ReturnType<typeof vi.fn>).mockClear();
    await tools["todo"]!.execute("call-2", { action: "toggle", id: 1 }, undefined, undefined, ctx);
    const calls = (pi.appendEntry as ReturnType<typeof vi.fn>).mock.calls;
    expect(calls).toContainEqual([
      "checklist",
      {
        items: [{ id: 1, text: "x", done: true }],
        title: "Todos",
      },
    ]);
  });

  it("emits checklist entry on clear (empty items)", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("c1", { action: "add", text: "x" }, undefined, undefined, ctx);
    (pi.appendEntry as ReturnType<typeof vi.fn>).mockClear();
    await tools["todo"]!.execute("c2", { action: "clear" }, undefined, undefined, ctx);
    const calls = (pi.appendEntry as ReturnType<typeof vi.fn>).mock.calls;
    expect(calls).toContainEqual(["checklist", { items: [], title: "Todos" }]);
  });

  it("does NOT emit checklist entry on list (read action)", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("c1", { action: "list" }, undefined, undefined, ctx);
    expect(pi.appendEntry).not.toHaveBeenCalled();
  });

  it("does NOT include handlerSubKey (read-only)", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("c1", { action: "add", text: "x" }, undefined, undefined, ctx);
    const calls = (pi.appendEntry as ReturnType<typeof vi.fn>).mock.calls;
    const callArgs = calls[0]?.[1] as { handlerSubKey?: unknown };
    expect(callArgs.handlerSubKey).toBeUndefined();
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/todo.test.ts -t "emits checklist"`
Expected: FAIL — `pi.appendEntry` is either not a function on the mock or not called by todoFactory.

- [ ] **Step 3: Update the TS source**

In `src/extensions-default/todo.ts`, add a small helper near the top inside `todoFactory` (after `let nextId = 1;`):

```ts
  /** Emit a read-only checklist custom entry mirroring the current todos state. */
  const emitChecklist = (): void => {
    pi.appendEntry("checklist", {
      items: todos.map((t) => ({ id: t.id, text: t.text, done: t.done })),
      title: "Todos",
    });
  };
```

Then in each state-changing case (`add`, `toggle`, `clear`) — but NOT `list` — add a call to `emitChecklist()` immediately after the existing `updateWidget(ctx)` call. There are three places; add one line per place:

For `add` (after the existing `updateWidget(ctx);` near line 148):
```ts
          updateWidget(ctx);
          emitChecklist();
```

For `toggle` (around line 175):
```ts
          updateWidget(ctx);
          emitChecklist();
```

For `clear` (around line 188):
```ts
          updateWidget(ctx);
          emitChecklist();
```

Do NOT add to the `list` case.

- [ ] **Step 4: Update the worker.ts CJS bundle to match**

In `src/agent/worker.ts`, find the `todoJsBundle` constant (starts around line 376). The bundle is an array of string-lines. Two changes:

(a) Near the top of the bundle's factory body (after `var nextId = 1;`), insert a new line for the emitChecklist helper. Find:

```js
    "  function reconstructState(ctx) {",
```

And insert ABOVE it:

```js
    "  function emitChecklist() {",
    "    pi.appendEntry(\"checklist\", {",
    "      items: todos.map(function(t) { return { id: t.id, text: t.text, done: t.done }; }),",
    "      title: \"Todos\",",
    "    });",
    "  }",
```

(b) In each of the three state-changing cases inside `execute`, add a call to `emitChecklist()` immediately after the existing `updateWidget(ctx);` line. Find each of these three occurrences:

```js
    "        updateWidget(ctx);",
```

After each one, insert (use `replace_all` if helpful, but verify there are EXACTLY three matches):

```js
    "        emitChecklist();",
```

There must be three additions — one for `add`, `toggle`, `clear`. Do not add one for `list`.

- [ ] **Step 5: Run test to verify TS-source tests pass**

Run: `npx vitest run tests/todo.test.ts`
Expected: PASS, including the 5 new tests + all existing todo tests.

- [ ] **Step 6: Commit**

```bash
git add src/extensions-default/todo.ts src/agent/worker.ts tests/todo.test.ts
git commit -m "$(cat <<'EOF'
feat(todo): emit read-only checklist entry on state-changing actions

After add/toggle/clear, the todo extension now appends a checklist
custom entry that the built-in Checklist renderer displays in chat
history. No handlerSubKey, so checkboxes are read-only — agent-only
mutation matches the design.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 10: Create the sample-checklist extension

**Files:**
- Create: `src/extensions-default/sample-checklist.ts`
- Modify: `src/extensions-default/index.ts` (export the factory)
- Modify: `src/agent/worker.ts` (add CJS bundle, register in writeSystemApprovals)
- Test: `tests/sample-checklist.test.ts`

A small interactive extension. The user runs `/checklist <comma-separated items>` and gets a tappable checklist. The extension reconstructs `lists` state on session_start from history.

- [ ] **Step 1: Write the failing test**

Create `tests/sample-checklist.test.ts`:

```ts
/**
 * Unit tests for the sample-checklist extension.
 *
 * The extension provides a /checklist slash command, owns a Map<subKey, items>
 * of user-facing lists, registers one onCustomEntryAction handler that routes
 * by subKey, and reconstructs state from session history on session_start.
 */
import { describe, it, expect, vi } from "vitest";
import { sampleChecklistFactory } from "../src/extensions-default/sample-checklist";

function buildPi() {
  const commands: Record<string, (args: unknown, ctx: unknown) => Promise<void>> = {};
  const eventHandlers: Record<string, Array<(event: unknown, ctx: unknown) => Promise<void>>> = {};
  let actionHandler: ((event: { subKey: string; action: string; payload: unknown; entryId: string }) => void) | null = null;

  const appendEntry = vi.fn();
  const pi = {
    registerCommand: vi.fn((name: string, def: { handler: typeof commands[string] }) => {
      commands[name] = def.handler;
    }),
    on: vi.fn((event: string, h: (typeof eventHandlers[string])[number]) => {
      eventHandlers[event] ??= [];
      eventHandlers[event]!.push(h);
    }),
    onCustomEntryAction: vi.fn((h: typeof actionHandler) => {
      actionHandler = h;
    }),
    appendEntry,
  };

  const ctx = {
    sessionManager: {
      getBranch: vi.fn().mockReturnValue([] as unknown[]),
    },
    ui: { notify: vi.fn() },
  };

  return {
    pi,
    ctx,
    commands,
    eventHandlers,
    getActionHandler: () => actionHandler,
    appendEntry,
  };
}

describe("sample-checklist", () => {
  it("registers /checklist slash command", () => {
    const { pi, commands } = buildPi();
    sampleChecklistFactory(pi as never);
    expect(commands["checklist"]).toBeDefined();
  });

  it("/checklist parses items and emits an interactive entry", async () => {
    const { pi, commands, ctx, appendEntry } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("milk, eggs, bread", ctx);
    expect(appendEntry).toHaveBeenCalledTimes(1);
    const [customType, data] = appendEntry.mock.calls[0]!;
    expect(customType).toBe("checklist");
    expect(data).toMatchObject({
      items: [
        { id: 1, text: "milk", done: false },
        { id: 2, text: "eggs", done: false },
        { id: 3, text: "bread", done: false },
      ],
    });
    expect((data as { handlerSubKey: string }).handlerSubKey).toBeTruthy();
  });

  it("toggle action mutates the right item and emits a new entry", async () => {
    const { pi, commands, ctx, appendEntry, getActionHandler } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("a, b, c", ctx);
    const firstCall = appendEntry.mock.calls[0]!;
    const subKey = (firstCall[1] as { handlerSubKey: string }).handlerSubKey;
    appendEntry.mockClear();

    getActionHandler()!({
      subKey,
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-1",
    });

    expect(appendEntry).toHaveBeenCalledTimes(1);
    const [, data] = appendEntry.mock.calls[0]!;
    expect((data as { items: { done: boolean }[] }).items[1].done).toBe(true);
  });

  it("dispatch with an unknown subKey is a silent no-op (no emit)", async () => {
    const { pi, appendEntry, getActionHandler } = buildPi();
    sampleChecklistFactory(pi as never);
    // No /checklist call → handler registered but lists Map is empty.
    getActionHandler()!({
      subKey: "never-existed",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "entry-99",
    });
    expect(appendEntry).not.toHaveBeenCalled();
  });

  it("session_start reconstructs lists from history (latest snapshot per subKey)", async () => {
    const { pi, eventHandlers, ctx, getActionHandler, appendEntry } = buildPi();
    sampleChecklistFactory(pi as never);

    // Two historical entries for subKey "list-A": the latest is the live state.
    // One historical entry for subKey "list-B".
    ctx.sessionManager.getBranch.mockReturnValue([
      {
        type: "custom_entry",
        customType: "checklist",
        data: {
          items: [{ id: 1, text: "milk", done: false }],
          handlerSubKey: "list-A",
          __pidroidExt: "sample-checklist",
        },
      },
      {
        type: "custom_entry",
        customType: "checklist",
        data: {
          items: [{ id: 1, text: "milk", done: true }],
          handlerSubKey: "list-A",
          __pidroidExt: "sample-checklist",
        },
      },
      {
        type: "custom_entry",
        customType: "checklist",
        data: {
          items: [{ id: 1, text: "deploy", done: false }],
          handlerSubKey: "list-B",
          __pidroidExt: "sample-checklist",
        },
      },
    ]);

    await eventHandlers["session_start"]![0]!({}, ctx);

    // Now toggle should work on both lists, mutating the latest reconstructed state.
    appendEntry.mockClear();
    getActionHandler()!({
      subKey: "list-A",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "old-entry",
    });
    expect(appendEntry).toHaveBeenCalledTimes(1);
    expect((appendEntry.mock.calls[0]![1] as { items: { done: boolean }[] }).items[0].done).toBe(false);

    appendEntry.mockClear();
    getActionHandler()!({
      subKey: "list-B",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "old-entry",
    });
    expect((appendEntry.mock.calls[0]![1] as { items: { done: boolean }[] }).items[0].done).toBe(true);
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/sample-checklist.test.ts`
Expected: FAIL with "Cannot find module '../src/extensions-default/sample-checklist'".

- [ ] **Step 3: Create the TS source**

Create `src/extensions-default/sample-checklist.ts`:

```ts
/**
 * sample-checklist — interactive checklist demo extension.
 *
 * Provides a /checklist slash command that takes a comma-separated list and
 * emits a checklist custom entry with checkboxes the user can tap. The
 * extension maintains a Map<subKey, items> of all user-created lists; on
 * session_start it reconstructs the latest snapshot per subKey from history.
 *
 * Demonstrates the interactive-custom-entry mechanism (PiDroid-specific
 * pi.onCustomEntryAction API; see docs/superpowers/specs/2026-05-25-checklist-renderer-design.md).
 */
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

interface ChecklistItem {
  id: number;
  text: string;
  done: boolean;
}

// Augment the upstream ExtensionAPI with PiDroid's extension-host injection.
// extension-host.wrapPiForExtension adds onCustomEntryAction at runtime.
interface PiDroidExtensionAPI extends ExtensionAPI {
  onCustomEntryAction(
    handler: (event: { subKey: string; action: string; payload: unknown; entryId: string }) => void,
  ): void;
}

export function sampleChecklistFactory(pi: ExtensionAPI): void {
  const piX = pi as PiDroidExtensionAPI;
  const lists = new Map<string, ChecklistItem[]>();

  const emit = (subKey: string): void => {
    const items = lists.get(subKey);
    if (!items) return;
    piX.appendEntry("checklist", {
      items: items.map((i) => ({ id: i.id, text: i.text, done: i.done })),
      title: subKey,
      handlerSubKey: subKey,
    });
  };

  /** Rebuild `lists` from session history — latest snapshot per subKey wins. */
  const reconstruct = (ctx: ExtensionContext): void => {
    lists.clear();
    const branch = ctx.sessionManager.getBranch();
    for (const entry of branch) {
      const e = entry as {
        type?: string;
        customType?: string;
        data?: { items?: ChecklistItem[]; handlerSubKey?: string; __pidroidExt?: string };
      };
      if (e.type !== "custom_entry") continue;
      if (e.customType !== "checklist") continue;
      if (e.data?.__pidroidExt !== "sample-checklist") continue;
      const subKey = e.data?.handlerSubKey;
      if (!subKey || !Array.isArray(e.data?.items)) continue;
      lists.set(subKey, e.data.items.map((i) => ({ id: i.id, text: i.text, done: i.done })));
    }
  };

  piX.on("session_start", async (_event, ctx) => reconstruct(ctx));
  piX.on("session_tree", async (_event, ctx) => reconstruct(ctx));

  piX.onCustomEntryAction((event) => {
    if (event.action !== "toggle") return;
    const items = lists.get(event.subKey);
    if (!items) return; // unknown subKey — drop
    const itemId = (event.payload as { itemId?: number })?.itemId;
    if (itemId === undefined) return;
    const item = items.find((i) => i.id === itemId);
    if (!item) return;
    item.done = !item.done;
    emit(event.subKey);
  });

  piX.registerCommand("checklist", {
    description: "Create an interactive checklist from a comma-separated list",
    handler: async (args: unknown, _ctx: ExtensionContext) => {
      const argString = typeof args === "string" ? args : "";
      const texts = argString
        .split(",")
        .map((s) => s.trim())
        .filter((s) => s.length > 0);
      if (texts.length === 0) return;
      const subKey = `list-${Date.now()}`;
      const items: ChecklistItem[] = texts.map((text, i) => ({ id: i + 1, text, done: false }));
      lists.set(subKey, items);
      emit(subKey);
    },
  });
}

export default sampleChecklistFactory;
```

- [ ] **Step 4: Run test to verify it passes**

Run: `npx vitest run tests/sample-checklist.test.ts`
Expected: PASS, 5 tests.

- [ ] **Step 5: Export from extensions-default/index.ts**

In `src/extensions-default/index.ts`, add the new export at the end:

```ts
export { sampleChecklistFactory } from "./sample-checklist";
```

- [ ] **Step 6: Add the CJS bundle and writeSystemApprovals entry in worker.ts**

In `src/agent/worker.ts`:

(a) Add the raw import near the other raw extension imports (around line 48):

```ts
import sampleChecklistSource from "../extensions-default/sample-checklist.ts?raw";
```

(b) In the `writeSystemApprovals` call (around line 179), add a new entry to the array:

```ts
      { name: "sample-checklist", source: sampleChecklistSource },
```

(c) After the existing extension bundle blocks (after `session-share.js` is written; search for the last `writeFileSync` of a `/resources/extensions/*.js` path), add a new bundle block. Use the following template:

```ts
  // Write the sample-checklist extension bundle. Provides /checklist slash
  // command that emits a tappable checklist via the interactive custom-entry
  // mechanism. Reconstructs lists state from history on session_start.
  const SAMPLE_CHECKLIST_JS_PATH = "/resources/extensions/sample-checklist.js";
  const sampleChecklistJsBundle = [
    "// sample-checklist — interactive checklist demo extension.",
    "// /checklist <comma-separated items> emits a tappable checklist.",
    "// Reconstructs lists state from session history on session_start.",
    "module.exports = function sampleChecklistFactory(pi) {",
    "  var lists = new Map();",
    "  function emit(subKey) {",
    "    var items = lists.get(subKey);",
    "    if (!items) return;",
    "    pi.appendEntry(\"checklist\", {",
    "      items: items.map(function(i) { return { id: i.id, text: i.text, done: i.done }; }),",
    "      title: subKey,",
    "      handlerSubKey: subKey,",
    "    });",
    "  }",
    "  function reconstruct(ctx) {",
    "    lists.clear();",
    "    var branch = ctx.sessionManager.getBranch();",
    "    for (var i = 0; i < branch.length; i++) {",
    "      var e = branch[i];",
    "      if (e.type !== \"custom_entry\") continue;",
    "      if (e.customType !== \"checklist\") continue;",
    "      if (!e.data || e.data.__pidroidExt !== \"sample-checklist\") continue;",
    "      var subKey = e.data.handlerSubKey;",
    "      if (!subKey || !Array.isArray(e.data.items)) continue;",
    "      lists.set(subKey, e.data.items.map(function(it) { return { id: it.id, text: it.text, done: it.done }; }));",
    "    }",
    "  }",
    "  pi.on(\"session_start\", async function(_e, ctx) { reconstruct(ctx); });",
    "  pi.on(\"session_tree\", async function(_e, ctx) { reconstruct(ctx); });",
    "  pi.onCustomEntryAction(function(event) {",
    "    if (event.action !== \"toggle\") return;",
    "    var items = lists.get(event.subKey);",
    "    if (!items) return;",
    "    var payload = event.payload || {};",
    "    if (payload.itemId === undefined) return;",
    "    var item = null;",
    "    for (var i = 0; i < items.length; i++) { if (items[i].id === payload.itemId) { item = items[i]; break; } }",
    "    if (!item) return;",
    "    item.done = !item.done;",
    "    emit(event.subKey);",
    "  });",
    "  pi.registerCommand(\"checklist\", {",
    "    description: \"Create an interactive checklist from a comma-separated list\",",
    "    handler: async function(args, _ctx) {",
    "      var argString = typeof args === \"string\" ? args : \"\";",
    "      var texts = argString.split(\",\").map(function(s) { return s.trim(); }).filter(function(s) { return s.length > 0; });",
    "      if (texts.length === 0) return;",
    "      var subKey = \"list-\" + Date.now();",
    "      var items = texts.map(function(text, i) { return { id: i + 1, text: text, done: false }; });",
    "      lists.set(subKey, items);",
    "      emit(subKey);",
    "    },",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(["resources", "extensions", "sample-checklist.js"]);
  writeFileSync(SAMPLE_CHECKLIST_JS_PATH, sampleChecklistJsBundle);
```

- [ ] **Step 7: Run the full unit suite to verify nothing regresses**

Run: `npm test`
Expected: PASS, all tests including the 5 new sample-checklist tests.

- [ ] **Step 8: Commit**

```bash
git add src/extensions-default/sample-checklist.ts src/extensions-default/index.ts src/agent/worker.ts tests/sample-checklist.test.ts
git commit -m "$(cat <<'EOF'
feat(extensions): add sample-checklist interactive demo extension

/checklist <comma-separated items> emits a tappable checklist. The
extension owns a Map<subKey,items>, registers one onCustomEntryAction
handler that routes by subKey, and reconstructs state from session
history on session_start/session_tree.

Demonstrates the interactive custom-entry mechanism end-to-end.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 11: Playwright E2E — read-only checklist from todo tool

**Files:**
- Create: `tests/e2e/checklist-readonly.spec.ts`

Scripts an LLM response via `PIDROID_MOCK_LLM=1` that invokes the `todo` tool with `add`. Asserts the resulting `checklist` entry renders with disabled checkboxes.

- [ ] **Step 1: Examine an existing E2E spec for patterns**

Run: `cat tests/e2e/default-extensions-journey.spec.ts | head -120`

Familiarize yourself with: the test fixture imports, `waitForWorkerBoot`, how a typical spec drives the editor + waits for entries to appear, how mock LLM responses are scripted.

- [ ] **Step 2: Write the test**

The mock LLM at `src/stubs/llm-fetch-mock.ts` already supports a sentinel format for scripting tool calls: typing `[MOCK_TOOL_USE:<toolName>:<inputJson>]` as the user prompt causes the mock to emit a synthetic Anthropic SSE stream that triggers the named tool. We use this directly — no mock changes needed.

Create `tests/e2e/checklist-readonly.spec.ts`:

```ts
/**
 * E2E: when the todo extension runs an add action, the resulting checklist
 * custom entry renders with disabled (read-only) checkboxes.
 *
 * Uses the [MOCK_TOOL_USE:todo:...] sentinel supported by
 * src/stubs/llm-fetch-mock.ts to deterministically trigger a todo(add) tool
 * call without depending on LLM behaviour.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("todo tool emits a read-only checklist entry", async ({ page }) => {
  await waitForWorkerBoot(page);

  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill('[MOCK_TOOL_USE:todo:{"action":"add","text":"buy milk"}]');
  await editor.press("Enter");

  // Wait for the checklist entry to appear in chat.
  const checklistRow = page.locator(".msg-checklist").first();
  await expect(checklistRow).toBeVisible({ timeout: 15_000 });

  // The checkbox inside should be present and disabled (read-only — no
  // handlerSubKey in the data emitted by the todo extension).
  const cb = checklistRow.locator('input[type="checkbox"]').first();
  await expect(cb).toBeVisible();
  await expect(cb).toBeDisabled();

  // Clicking the disabled checkbox should NOT generate a new checklist entry.
  await cb.click({ force: true });
  await page.waitForTimeout(500);
  await expect(page.locator(".msg-checklist")).toHaveCount(1);
});
```

- [ ] **Step 3: Run the spec**

Run: `npm run test:e2e -- tests/e2e/checklist-readonly.spec.ts`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/checklist-readonly.spec.ts
git commit -m "$(cat <<'EOF'
test(e2e): verify todo tool emits read-only checklist entry

Uses the [MOCK_TOOL_USE:todo:...] sentinel to deterministically trigger
a todo(add) call. Asserts the checklist entry renders with a disabled
checkbox that doesn't respond to clicks.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 12: Playwright E2E — interactive checklist (sample extension)

**Files:**
- Create: `tests/e2e/checklist-interactive.spec.ts`

End-to-end interactivity round-trip: `/checklist` creates a list, user clicks a checkbox, a new entry appears with the toggled state. Plus historical-snapshot assertion: tapping an OLD entry mutates current state but leaves the historical entry visibly unchanged.

- [ ] **Step 1: Write the test**

Create `tests/e2e/checklist-interactive.spec.ts`:

```ts
/**
 * E2E: interactive checklist round-trip and historical-snapshot semantics.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("user can create and toggle items in an interactive checklist", async ({ page }) => {
  await waitForWorkerBoot(page);

  // Wait for /checklist command to appear in the slash dropdown so we know
  // the sample-checklist extension has loaded.
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: "checklist" }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // Create a checklist.
  await editor.fill("/checklist groceries: milk, eggs, bread");
  await editor.press("Enter");

  // Wait for the first checklist entry.
  const firstEntry = page.locator(".msg-checklist").first();
  await expect(firstEntry).toBeVisible({ timeout: 8_000 });

  // It should have 3 enabled checkboxes (eggs is index 1 = id 2).
  const checkboxes = firstEntry.locator('input[type="checkbox"]');
  await expect(checkboxes).toHaveCount(3);
  for (let i = 0; i < 3; i++) {
    await expect(checkboxes.nth(i)).toBeEnabled();
    await expect(checkboxes.nth(i)).not.toBeChecked();
  }

  // Tap the "eggs" checkbox.
  await checkboxes.nth(1).click();

  // A NEW checklist entry should appear with eggs toggled.
  await expect(page.locator(".msg-checklist")).toHaveCount(2, { timeout: 8_000 });
  const newEntry = page.locator(".msg-checklist").nth(1);
  await expect(newEntry.locator('input[type="checkbox"]').nth(1)).toBeChecked();

  // Historical-snapshot semantics: tap a checkbox in the OLDEST entry; a
  // NEW entry should appear with the latest state (eggs done + milk done),
  // while the original entry's checkboxes stay visibly unchanged.
  await firstEntry.locator('input[type="checkbox"]').nth(0).click();
  await expect(page.locator(".msg-checklist")).toHaveCount(3, { timeout: 8_000 });
  const thirdEntry = page.locator(".msg-checklist").nth(2);
  await expect(thirdEntry.locator('input[type="checkbox"]').nth(0)).toBeChecked(); // milk
  await expect(thirdEntry.locator('input[type="checkbox"]').nth(1)).toBeChecked(); // eggs
  // Original entry's checkboxes are unchanged (snapshot).
  await expect(firstEntry.locator('input[type="checkbox"]').nth(0)).not.toBeChecked();
  await expect(firstEntry.locator('input[type="checkbox"]').nth(1)).not.toBeChecked();
});
```

- [ ] **Step 2: Run the spec**

Run: `npm run test:e2e -- tests/e2e/checklist-interactive.spec.ts`
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/checklist-interactive.spec.ts
git commit -m "$(cat <<'EOF'
test(e2e): interactive checklist round-trip + historical snapshots

Drives /checklist, taps checkboxes, asserts new entries appear with
toggled state. Verifies historical-entry taps mutate current state
without visually changing the snapshot.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 13: Playwright E2E — reload journey (multi-list + reconstruction)

**Files:**
- Create: `tests/e2e/checklist-reload-journey.spec.ts`

The journey test. Creates TWO lists (same extension, multiple subKeys), toggles items in each, reloads the page (which restarts the worker and replays from JSONL), verifies both lists reconstruct, taps in both, asserts new entries with right state. Also verifies coexistence with the todo extension's read-only checklist.

- [ ] **Step 1: Examine the existing reload pattern**

Run: `grep -n "page.reload\|new worker" tests/e2e/default-extensions-journey.spec.ts`

Look for how the existing journeys drive a reload. Usually `page.reload()` plus `waitForWorkerBoot()` again.

- [ ] **Step 2: Write the journey test**

Create `tests/e2e/checklist-reload-journey.spec.ts`:

```ts
/**
 * E2E journey: multi-list + reload + reconstruction.
 *
 * (1) /checklist groceries: milk, eggs, bread
 * (2) /checklist work: review pr, deploy
 * (3) toggle items in each list — assert new entries for the right list
 * (4) reload page (restart worker, replay from JSONL)
 * (5) assert both lists reconstructed
 * (6) tap items in both, assert new entries with right state
 * (7) coexistence: trigger a todo(add) which emits a read-only checklist
 *     entry, assert it lives alongside the interactive ones with checkboxes
 *     disabled (and doesn't cross-route).
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("checklist reload journey: multi-list, reconstruction, coexistence", async ({ page }) => {
  await waitForWorkerBoot(page);

  const editor = page.getByPlaceholder(/Type a message/);

  // Wait for the /checklist command to be available.
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: "checklist" }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // (1) + (2): create two lists.
  await editor.fill("/checklist groceries: milk, eggs, bread");
  await editor.press("Enter");
  await expect(page.locator(".msg-checklist")).toHaveCount(1, { timeout: 8_000 });

  await editor.fill("/checklist work: review pr, deploy");
  await editor.press("Enter");
  await expect(page.locator(".msg-checklist")).toHaveCount(2, { timeout: 8_000 });

  // (3) toggle "eggs" in groceries (entry 0, item 1).
  const grocery = page.locator(".msg-checklist").nth(0);
  await grocery.locator('input[type="checkbox"]').nth(1).click();
  await expect(page.locator(".msg-checklist")).toHaveCount(3, { timeout: 8_000 });
  const groceryUpdated = page.locator(".msg-checklist").nth(2);
  await expect(groceryUpdated.locator('input[type="checkbox"]').nth(1)).toBeChecked();

  // Toggle "deploy" in work (original entry was at index 1, item 1).
  const work = page.locator(".msg-checklist").nth(1);
  await work.locator('input[type="checkbox"]').nth(1).click();
  await expect(page.locator(".msg-checklist")).toHaveCount(4, { timeout: 8_000 });
  const workUpdated = page.locator(".msg-checklist").nth(3);
  await expect(workUpdated.locator('input[type="checkbox"]').nth(1)).toBeChecked();

  // (4) reload — restart worker.
  await page.reload();
  await waitForWorkerBoot(page);

  // (5) all 4 entries should still be there.
  await expect(page.locator(".msg-checklist")).toHaveCount(4, { timeout: 8_000 });

  // (6) tap a milk checkbox in the older groceries snapshot — new entry,
  // groceries-only state. Eggs should still be done; milk should now be done.
  const oldGrocery = page.locator(".msg-checklist").nth(0);
  await oldGrocery.locator('input[type="checkbox"]').nth(0).click();
  await expect(page.locator(".msg-checklist")).toHaveCount(5, { timeout: 8_000 });
  const reGrocery = page.locator(".msg-checklist").nth(4);
  await expect(reGrocery.locator('input[type="checkbox"]').nth(0)).toBeChecked(); // milk
  await expect(reGrocery.locator('input[type="checkbox"]').nth(1)).toBeChecked(); // eggs

  // Tap review-pr in the older work snapshot.
  const oldWork = page.locator(".msg-checklist").nth(1);
  await oldWork.locator('input[type="checkbox"]').nth(0).click();
  await expect(page.locator(".msg-checklist")).toHaveCount(6, { timeout: 8_000 });
  const reWork = page.locator(".msg-checklist").nth(5);
  await expect(reWork.locator('input[type="checkbox"]').nth(0)).toBeChecked();
  await expect(reWork.locator('input[type="checkbox"]').nth(1)).toBeChecked();

  // (7) trigger a todo(add) tool call so a READ-ONLY checklist appears.
  await editor.fill("add a todo: buy stamps");
  await editor.press("Enter");
  // A new checklist entry from the todo tool should appear; checkboxes disabled.
  await expect(page.locator(".msg-checklist")).toHaveCount(7, { timeout: 15_000 });
  const todoEntry = page.locator(".msg-checklist").nth(6);
  await expect(todoEntry.locator('input[type="checkbox"]').first()).toBeDisabled();
  // Make sure tapping the disabled checkbox doesn't generate any new entry.
  await todoEntry.locator('input[type="checkbox"]').first().click({ force: true });
  // Give a beat for any spurious round-trip — count must stay at 7.
  await page.waitForTimeout(500);
  await expect(page.locator(".msg-checklist")).toHaveCount(7);
});
```

- [ ] **Step 3: Run the spec**

Run: `npm run test:e2e -- tests/e2e/checklist-reload-journey.spec.ts`
Expected: PASS.

If the reconstruction race manifests (handler not registered before user taps), you may see flaky results. The expected behavior is that after `waitForWorkerBoot` resolves, the extension's session_start has fired and reconstruction is complete. If you observe flakes, add a small wait for the slash dropdown to repopulate `/checklist` before proceeding.

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/checklist-reload-journey.spec.ts
git commit -m "$(cat <<'EOF'
test(e2e): checklist reload journey (multi-list, reconstruction, coexistence)

End-to-end journey: two interactive lists in the same extension survive
a worker restart, taps on post-reload old entries route to current
reconstructed state, and the todo extension's read-only checklist
coexists without cross-routing.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 14: Android emulator spec for interactive checklist

**Files:**
- Create: `tests/android/checklist-interactive.spec.ts`

Same scenario as the Playwright interactive spec, running on the emulator's real WebView. Required because we modified `src/agent/**` (extension-host + opfs-resource-loader + worker.ts bundles) and added a new postMessage main→worker path that has historically been a flake source on Android.

The Android specs drive the page via CDP (`evaluateInTarget`) — no Playwright-style page object. The test does DOM manipulation directly: types into the editor, dispatches a synthetic click on the checkbox, polls for the new entry, and verifies state.

- [ ] **Step 1: Write the Android spec**

Create `tests/android/checklist-interactive.spec.ts`:

```ts
/**
 * Android emulator: end-to-end interactive checklist round-trip on a real
 * WebView. Verifies the cross-thread custom_entry_action wire works on
 * Chromium-Android (which has historically had structured-clone /
 * MessagePort quirks the unit suite can't catch).
 *
 * Flow:
 *   1. Boot the app clean (clearAppData + startApp).
 *   2. Wait for the agent worker boot marker.
 *   3. Wait for the /checklist slash command to appear (extension loaded).
 *   4. Type "/checklist a, b, c" into the editor and submit.
 *   5. Wait for .msg-checklist to appear.
 *   6. Programmatically click the middle checkbox.
 *   7. Wait for a SECOND .msg-checklist to appear with item 'b' toggled.
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";

async function waitForWebView(): Promise<number> {
  await removeAllForwards();
  return waitFor(
    0,
    async () => {
      try { return await forwardWebViewCdp(); } catch { return undefined; }
    },
    { timeoutMs: 60_000, pollMs: 500, label: "WebView CDP socket" },
  );
}

async function waitForWorkerBoot(port: number): Promise<void> {
  await waitFor(
    port,
    async () => {
      const log = await dumpLogcat();
      return log.includes("[pidroid] agent worker started") ? true : undefined;
    },
    { timeoutMs: 30_000, label: "agent worker boot marker" },
  );
}

/** Poll until a CSS selector exists in the page and return its element count. */
async function waitForElementCount(port: number, selector: string, count: number, timeoutMs = 15_000): Promise<void> {
  await waitFor(
    port,
    async (p) => {
      const got = (await evaluateInTarget(p, "page", `document.querySelectorAll(${JSON.stringify(selector)}).length`)) as number;
      return got >= count ? true : undefined;
    },
    { timeoutMs, label: `selector "${selector}" count >= ${count}` },
  );
}

let cdpPort = 0;

describe("android: interactive checklist round-trip", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }
    await forceStopApp();
    await clearAppData();
    await clearLogcat();
    await startApp();
    cdpPort = await waitForWebView();
    await waitForWorkerBoot(cdpPort);
  }, 120_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it("creates an interactive checklist and toggles an item end-to-end", async () => {
    // Wait until the /checklist command is registered (sample-checklist loaded).
    await waitFor(
      cdpPort,
      async (p) => {
        const has = (await evaluateInTarget(p, "page", `
          (async () => {
            if (typeof window.__pidroidTest?.getCommands !== 'function') return false;
            const cmds = await window.__pidroidTest.getCommands();
            return cmds.some(c => c.name === '/checklist');
          })()
        `)) as boolean;
        return has ? true : undefined;
      },
      { timeoutMs: 30_000, label: "/checklist command registered" },
    );

    // Drive the editor: type the slash command and submit (Enter).
    await evaluateInTarget(cdpPort, "page", `
      (() => {
        const ed = document.querySelector('textarea, input[type="text"]');
        if (!ed) throw new Error('editor not found');
        const setter = Object.getOwnPropertyDescriptor(ed.constructor.prototype, 'value').set;
        setter.call(ed, '/checklist a, b, c');
        ed.dispatchEvent(new Event('input', { bubbles: true }));
        ed.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      })()
    `);

    // Wait for the first checklist entry.
    await waitForElementCount(cdpPort, '.msg-checklist', 1);

    // Verify three enabled checkboxes; none checked.
    const initialState = (await evaluateInTarget(cdpPort, "page", `
      JSON.stringify(Array.from(document.querySelectorAll('.msg-checklist input[type=checkbox]')).map(cb => ({
        disabled: cb.disabled, checked: cb.checked,
      })))
    `)) as string;
    const parsed = JSON.parse(initialState) as { disabled: boolean; checked: boolean }[];
    expect(parsed).toHaveLength(3);
    expect(parsed.every(s => s.disabled === false && s.checked === false)).toBe(true);

    // Click the middle checkbox (index 1 = item 'b' = id 2).
    await evaluateInTarget(cdpPort, "page", `
      (() => {
        const cb = document.querySelectorAll('.msg-checklist input[type=checkbox]')[1];
        cb.click();
      })()
    `);

    // Wait for the SECOND checklist entry to appear (state-mutating emit).
    await waitForElementCount(cdpPort, '.msg-checklist', 2, 15_000);

    // Verify the new entry has item 'b' checked.
    const newState = (await evaluateInTarget(cdpPort, "page", `
      JSON.stringify(Array.from(document.querySelectorAll('.msg-checklist'))[1]
        .querySelectorAll('input[type=checkbox]'))
        .replace(/^\\[|\\]$/g, '')
    `)) as string;
    // Easier: just check the third checkbox's checked state via a fresh query.
    const secondEntryItemBChecked = (await evaluateInTarget(cdpPort, "page", `
      document.querySelectorAll('.msg-checklist')[1]
        .querySelectorAll('input[type=checkbox]')[1].checked
    `)) as boolean;
    expect(secondEntryItemBChecked).toBe(true);
  }, 60_000);
});
```

- [ ] **Step 2: Verify an emulator is available**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
Expected: one device listed (an `emulator-XXXX` line). If none, start one per AGENTS.md guidance:
```
emulator -list-avds
emulator -avd <name> -no-snapshot-load &
adb wait-for-device
```

- [ ] **Step 3: Run the Android test**

Run: `npm run test:android -- tests/android/checklist-interactive.spec.ts`
Expected: PASS. Allow up to ~5 minutes (incremental APK build + install + spec run).

If FAIL because of an Android-specific quirk (CSP, structured-clone serialization of the new wire variant, MessagePort transfer timing), iterate on the implementation — the unit suite cannot catch these. Common things to check:
- logcat for `EvalError` or `Content Security Policy` violations on the new wire path
- whether the `custom_entry_action` command reaches the worker side (add a temporary `console.log` in `pi-rpc-server.ts` if needed)
- whether the response `custom_entry_appended` reaches the main thread (similarly temp-log on the main side)

- [ ] **Step 4: Commit**

```bash
git add tests/android/checklist-interactive.spec.ts
git commit -m "$(cat <<'EOF'
test(android): interactive checklist round-trip on real WebView

Same scenario as the Playwright interactive spec, running on the
emulator. Required by AGENTS.md because we modified src/agent/**
and added a new main→worker postMessage path that's historically
been flake-prone on Android Chromium.

Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

### Task 15: Final verification — full unit suite, e2e, android, type-check

**Files:**
- No file changes — verification only.

Run all three layers end-to-end. Confirms nothing has regressed.

- [ ] **Step 1: TypeScript type-check**

Run: `npm run build`
Expected: PASS (no `.js` files emitted — this is `tsc --noEmit && vite build`). Any TS error here is a real bug.

- [ ] **Step 2: Full unit suite**

Run: `npm test`
Expected: PASS, all tests green. This includes the new tests:
- `tests/pi-rpc-custom-entry-action.test.ts`
- `tests/extension-host.test.ts`
- `tests/pi-rpc-client-send-action.test.ts`
- `tests/checklist.test.tsx`
- `tests/sample-checklist.test.ts`
- `tests/todo.test.ts` (extended)

- [ ] **Step 3: Full Playwright suite**

Run: `npm run test:e2e`
Expected: PASS, all Playwright tests green including the 3 new specs.

- [ ] **Step 4: Android suite (bash fast subset is sufficient if you have time pressure)**

Run: `npm run test:android` (or `npm run test:android:bash` for the ~90 s subset)
Expected: PASS. Required per AGENTS.md because of `src/agent/**` changes.

If the bash subset is what you ran, you must still confirm the Android `checklist-interactive` spec passes (Task 14 step 4 already does this).

- [ ] **Step 5: No commit needed — just confirm green CI-equivalent state.**

If everything is green, the implementation is complete. The remaining work belongs to the `superpowers:finishing-a-development-branch` skill (PR creation, merge decision).
