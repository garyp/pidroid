# Custom-Message Surface Rendering Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Thread a worker-computed `hasSurface` flag through the custom-message live and resume paths so `sendMessage`-based extensions render their A2UI surface generically, letting us delete the five per-type registrations in `src/ui/renderers/builtins.tsx`.

**Architecture:** Mirror the already-merged custom-**entry** `hasSurface` mechanism onto the custom-**message** path. `SurfaceRuntime.materialize()` already factory-gates surface creation, so `hasSurface == surfaceRuntime.hasRenderer(customType)`; the only gap is reporting that flag to the main thread on both the live event (`custom_message_appended`) and the resume reconstruction (`get_messages` annotation → `messagesFromHistory`). `CustomMessage`/`MessageList` already consume `hasSurface` unchanged.

**Tech Stack:** TypeScript (strict), React 19, Vitest (node + jsdom), Playwright, Tauri 2 / pi-coding-agent worker.

## Global Constraints

- TS strict mode; `verbatimModuleSyntax`; `noUnusedLocals`/`noUnusedParameters` on — an unused import breaks the build.
- Type composition with upstream: don't redeclare upstream types; reuse existing PiDroid types (`CustomMessageLite` etc.).
- Worker-side changes (`src/agent/**`, `src/pi-rpc/types.ts`) require an Android on-device run before DONE (AGENTS.md). The relevant on-device guard is `tests/android/a2ui-checklist.spec.ts`.
- `npm test` (vitest, node) is the default suite; keep green. `npm run build` = `tsc --noEmit && vite build` (type-checks).
- Playwright e2e local invocation in this sandbox: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-<n>/chrome-linux/chrome npm run test:e2e` (adjust `<n>`); unset in CI.

---

### Task 1: Live path — emit `hasSurface` on `custom_message_appended`

**Files:**
- Modify: `src/pi-rpc/types.ts` (the `custom_message_appended` event member, around line 432-438)
- Modify: `src/agent/pi-rpc-server.ts` (`installCustomMessageEntryInterceptor`, around line 375-400)
- Modify: `src/ui/ChatView.tsx` (the `custom_message_appended` event handler, around line 935-953)
- Test: `tests/pi-rpc-custom-message-entry.test.ts`

**Interfaces:**
- Consumes: existing `surfaceRuntime.hasRenderer(customType: string): boolean` and `syncRenderers(): void` (both already defined in `pi-rpc-server.ts`); `wrapPiForExtension(name, raw, deps?)` and `resetRegisteredRenderers()` from `src/agent/extension-host.ts`.
- Produces: `custom_message_appended` event now carries `hasSurface?: boolean`. Consumed by ChatView (this task) and asserted by tests.

- [ ] **Step 1: Add the failing worker test**

Append two tests to the `describe("pi-rpc-server: custom_message_appended", …)` block in `tests/pi-rpc-custom-message-entry.test.ts`. First add these imports at the top of the file (next to the existing imports):

```ts
import { wrapPiForExtension, resetRegisteredRenderers } from "../src/agent/extension-host";
```

Add a reset in the existing `beforeEach` (or add one) so renderer registrations don't leak between tests:

```ts
beforeEach(() => {
  entryIdCounter = 0;
  resetRegisteredRenderers();
});
```

Then the tests:

```ts
it("sets hasSurface:true on custom_message_appended when a widget factory is registered for the type", async () => {
  // Register a widget factory for "checklist" into the module-level renderer
  // registry that the server's syncRenderers() pulls from. A stub Widget is
  // enough — hasRenderer() only checks the map has the key.
  const wrapped = wrapPiForExtension("test", {} as never);
  (wrapped as unknown as {
    registerMessageRenderer: (t: string, f: () => { render(): void; onAction(): void }) => void;
  }).registerMessageRenderer("checklist", () => ({ render() {}, onAction() {} }));

  const { port1: serverPort, port2: clientPort } = createInMemoryChannel();
  const session = makeFakeSession();
  const runtime = makeFakeRuntime(session);
  const receivedEvents: PiRpcEvent[] = [];
  clientPort.onmessage = ({ data }) => {
    if (data && typeof data === "object" && "type" in (data as object)) {
      receivedEvents.push(data as PiRpcEvent);
    }
  };

  createPiRpcServer({ port: serverPort, runtime });
  await flushMicrotasks();

  session.sessionManager.appendCustomMessageEntry("checklist", "", true, { items: [] });
  await flushMicrotasks();

  const ev = receivedEvents.find((e) => e.type === "custom_message_appended") as Extract<
    PiRpcEvent,
    { type: "custom_message_appended" }
  >;
  expect(ev.hasSurface).toBe(true);
});

it("sets hasSurface:false on custom_message_appended when no factory is registered for the type", async () => {
  const { port1: serverPort, port2: clientPort } = createInMemoryChannel();
  const session = makeFakeSession();
  const runtime = makeFakeRuntime(session);
  const receivedEvents: PiRpcEvent[] = [];
  clientPort.onmessage = ({ data }) => {
    if (data && typeof data === "object" && "type" in (data as object)) {
      receivedEvents.push(data as PiRpcEvent);
    }
  };

  createPiRpcServer({ port: serverPort, runtime });
  await flushMicrotasks();

  session.sessionManager.appendCustomMessageEntry("no_factory_type", "", true, {});
  await flushMicrotasks();

  const ev = receivedEvents.find((e) => e.type === "custom_message_appended") as Extract<
    PiRpcEvent,
    { type: "custom_message_appended" }
  >;
  expect(ev.hasSurface).toBe(false);
});
```

- [ ] **Step 2: Run the test — verify it fails**

Run: `npx vitest run tests/pi-rpc-custom-message-entry.test.ts -t "hasSurface"`
Expected: FAIL — `ev.hasSurface` is `undefined` (field not yet emitted). If the file has no `flushMicrotasks` in scope, reuse the same helper the existing tests in this file already call (`await flushMicrotasks()`); it is defined/imported there.

- [ ] **Step 3: Add the wire field**

In `src/pi-rpc/types.ts`, add `hasSurface?: boolean;` to the `custom_message_appended` member (mirroring the `custom_entry_appended` member which already has it):

```ts
  | {
      type: "custom_message_appended";
      entryId: string;
      customType: string;
      content: string | unknown[];
      display: boolean;
      details: unknown;
      hasSurface?: boolean;
    }
```

- [ ] **Step 4: Emit `hasSurface` from the interceptor**

In `src/agent/pi-rpc-server.ts`, inside `installCustomMessageEntryInterceptor`'s `patched` function, reorder so `syncRenderers()` runs first, compute `hasSurface`, and add it to the event. Replace the current head of `patched` (from `const entryId = original.call(...)` through the `sendEvent(...)` and the `syncRenderers();` line) with:

```ts
      const entryId = original.call(this, customType, content, display, details);
      syncRenderers();
      const hasSurface = surfaceRuntime.hasRenderer(customType);
      sendEvent(port, {
        type: "custom_message_appended",
        entryId,
        customType,
        content,
        display,
        details: details ?? null,
        hasSurface,
      });
      if (display !== false) {
        surfaceRuntime.materialize({
          entryId,
          customType,
          display: true,
          content,
          details: details ?? null,
        } satisfies CustomMessageLite);
      }
```

(The old code called `syncRenderers()` *after* `sendEvent` and *before* the `if (display !== false)` materialize block; moving it above `sendEvent` is required so `hasRenderer` is accurate, and materialize still runs afterward exactly as before. Leave the force-persist block below unchanged.)

- [ ] **Step 5: Set `hasSurface` on the ChatView live entry**

In `src/ui/ChatView.tsx`, the `custom_message_appended` handler currently pushes a `kind:"custom"` entry with no `hasSurface`. Add it:

```ts
    case "custom_message_appended":
      if (!event.display) return;
      setMessages((prev) => [
        ...prev,
        {
          id: event.entryId,
          kind: "custom" as const,
          type: event.customType,
          data: event.details,
          hasSurface: event.hasSurface,
        },
      ]);
      return;
```

- [ ] **Step 6: Run tests — verify they pass**

Run: `npx vitest run tests/pi-rpc-custom-message-entry.test.ts`
Expected: PASS (all, including the two new `hasSurface` tests).

- [ ] **Step 7: Type-check**

Run: `npm run build`
Expected: no TS errors; `✓ built`.

- [ ] **Step 8: Commit**

```bash
git add src/pi-rpc/types.ts src/agent/pi-rpc-server.ts src/ui/ChatView.tsx tests/pi-rpc-custom-message-entry.test.ts
git commit -m "feat(a2ui): emit hasSurface on custom_message_appended (live path)"
```

---

### Task 2: Resume path — annotate `hasSurface` in `get_messages` and read it in `messagesFromHistory`

**Files:**
- Modify: `src/agent/pi-rpc-server.ts` (`get_messages` handler annotation loop, around line 1011-1025)
- Modify: `src/ui/ChatView.tsx` (`messagesFromHistory`, the `role === "custom"` branch, around line 111-124)
- Test: `tests/messages-from-history.test.ts`

**Interfaces:**
- Consumes: `hasSurface` now present on `custom_message_appended` (Task 1) and the same `surfaceRuntime.hasRenderer(customType)` used server-side.
- Produces: `messagesFromHistory` reconstructs a `kind:"custom"` entry with `hasSurface: boolean` read from the server-annotated `hasSurface` field on each `role:"custom"` history message.

**Test coverage note:** the pure main-thread read (`messagesFromHistory`) is unit-tested here (Step 1). The worker-side `get_messages` annotation (Step 5) is intentionally not given a dedicated worker unit test — its harness needs `buildSessionContext()` + `getEntries()` fakes, and the existing sibling `entryId` annotation is covered the same way: `messagesFromHistory` unit tests plus the end-to-end reload path in `a2ui-checklist-journey.spec.ts` (run in Task 3 Step 5), which is the real guard that `get_messages` reports `hasSurface` correctly on resume.

- [ ] **Step 1: Add the failing unit test**

Add to `tests/messages-from-history.test.ts` (near the existing "uses the server-annotated id field…" test):

```ts
it("carries the server-annotated hasSurface flag onto the custom entry", () => {
  const entries = messagesFromHistory([
    {
      role: "custom",
      customType: "checklist",
      display: true,
      id: "msg-entry-7",
      hasSurface: true,
      details: { listId: "L1", items: [] },
    },
  ]);
  expect(entries).toHaveLength(1);
  expect(entries[0]).toMatchObject({ kind: "custom", type: "checklist", hasSurface: true });
});

it("sets hasSurface:false on the custom entry when the server did not annotate a surface", () => {
  const entries = messagesFromHistory([
    { role: "custom", customType: "plain_note", display: true, details: {} },
  ]);
  expect(entries).toHaveLength(1);
  expect(entries[0]).toMatchObject({ kind: "custom", type: "plain_note", hasSurface: false });
});
```

- [ ] **Step 2: Run the test — verify it fails**

Run: `npx vitest run tests/messages-from-history.test.ts -t "hasSurface"`
Expected: FAIL — the reconstructed entry has no `hasSurface` property.

- [ ] **Step 3: Read `hasSurface` in `messagesFromHistory`**

In `src/ui/ChatView.tsx`, in the `role === "custom"` branch of `messagesFromHistory`, add `hasSurface` to the pushed entry:

```ts
      const entryId = typeof msg["id"] === "string" && msg["id"] ? msg["id"] : `hist-${i}-0`;
      entries.push({
        id: entryId,
        kind: "custom",
        type: msg["customType"],
        data: msg["details"] ?? null,
        hasSurface: msg["hasSurface"] === true,
      });
```

- [ ] **Step 4: Run the unit test — verify it passes**

Run: `npx vitest run tests/messages-from-history.test.ts`
Expected: PASS (all, including the two new tests).

- [ ] **Step 5: Annotate `hasSurface` in the worker's `get_messages`**

In `src/agent/pi-rpc-server.ts`, in the `get_messages` handler's annotation `.map(...)`, the display:true branch currently returns `{ ...m, id: entry.id }`. Add `hasSurface`:

```ts
          const entry = displayTrueEntries[customMsgEntryIdx++];
          if (!entry) return msg;
          // Attach the real entryId (for surfaceIdForEntry) and whether this
          // custom type has a registered widget factory, so the main thread can
          // render the A2UI surface container on resume without a per-type core
          // registration. hasRenderer is accurate here: materializeFromHistory()
          // ran syncRenderers() at boot / session switch.
          return { ...m, id: entry.id, hasSurface: surfaceRuntime.hasRenderer(entry.customType) };
```

- [ ] **Step 6: Type-check**

Run: `npm run build`
Expected: no TS errors; `✓ built`.

- [ ] **Step 7: Commit**

```bash
git add src/agent/pi-rpc-server.ts src/ui/ChatView.tsx tests/messages-from-history.test.ts
git commit -m "feat(a2ui): annotate hasSurface on get_messages custom messages (resume path)"
```

---

### Task 3: Delete `builtins.tsx` and its consumers

**Files:**
- Delete: `src/ui/renderers/builtins.tsx`
- Modify: `src/App.tsx` (remove the side-effect import at line 22)
- Modify: `tests/checklist.test.tsx` (drop the `builtins` import; update the "checklist routes to A2uiSurfaceContainer" test to drive rendering via the `hasSurface` prop instead of the deleted registration)

**Interfaces:**
- Consumes: `hasSurface` threaded through both live (Task 1) and resume (Task 2) — this is why deleting the registrations is now safe.
- Produces: nothing new. Surface-backed custom messages render via `hasSurface`; `message-renderer-registry` + `getMessageRenderer` stay as the extension point for main-thread React renderers and the `[custom: type]` fallback.

- [ ] **Step 1: Delete the file and its import**

```bash
git rm src/ui/renderers/builtins.tsx
```

In `src/App.tsx`, delete the line:

```ts
import "./ui/renderers/builtins"; // side-effect: registers "checklist" renderer
```

- [ ] **Step 2: Update `tests/checklist.test.tsx`**

Remove the builtins side-effect import:

```ts
// DELETE this line:
import "../src/ui/renderers/builtins"; // side-effect: registers "checklist"
```

The first test ("passes the chat entry's id as the second arg to registered renderers") registers its own `"test-cap"` renderer and needs no change. Replace the second test so it drives the surface branch via the `hasSurface` prop (the new mechanism) instead of relying on the deleted `"checklist"` registration:

```ts
  it("checklist type routes to A2uiSurfaceContainer via hasSurface and renders nothing without surface ops", () => {
    setRpcClientForRenderers(null);
    const { container } = render(
      <CustomMessage
        entryId="entry-xyz"
        type="checklist"
        data={{ items: [{ id: 1, label: "a", done: false }], listId: "list-1" }}
        hasSurface={true}
      />,
    );
    // hasSurface routes to A2uiSurfaceContainer, which renders nothing until a
    // surface_op populates the store — so no checkbox, and no [custom] fallback.
    expect(container.querySelector('input[type="checkbox"]')).toBeNull();
    expect(container.textContent).not.toMatch(/\[custom:/);
  });
```

- [ ] **Step 3: Type-check (catches any missed reference / unused import)**

Run: `npm run build`
Expected: no TS errors; `✓ built`. (A leftover `builtins` reference or now-unused import would fail here under `noUnusedLocals`.)

- [ ] **Step 4: Run the full unit suite**

Run: `npm test`
Expected: PASS — all files, including `tests/checklist.test.tsx`, `tests/messages-from-history.test.ts`, `tests/pi-rpc-custom-message-entry.test.ts`, `tests/custom-entry-surface.test.tsx`.

- [ ] **Step 5: Run the A2UI e2e specs (live + session-switch + reload/resume)**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-<n>/chrome-linux/chrome npm run test:e2e -- a2ui-checklist-journey a2ui-checklist checklist-interactive checklist-readonly a2ui-phase`
Expected: PASS. `a2ui-checklist-journey.spec.ts` is the key guard — it renders a checklist live, switches sessions and back, **and** `page.reload()`s (worker restart → `get_messages` resume) then asserts the surface re-materialises and stays interactive. If it stays green, both the live and resume `hasSurface` paths work without `builtins.tsx`.

- [ ] **Step 6: Commit**

```bash
git add src/App.tsx tests/checklist.test.tsx
git commit -m "refactor(a2ui): delete builtins.tsx custom-message registrations (superseded by hasSurface)"
```

---

### Task 4: Android on-device verification (mandatory)

**Files:** none (verification only).

**Interfaces:** exercises the Task 1/2 wire changes (`hasSurface` on `custom_message_appended` + `get_messages`) through real Tauri IPC / MessagePort / WebView.

- [ ] **Step 1: Confirm an emulator/device is attached**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
Expected: at least one device listed. If none, start one (`emulator -list-avds` → `emulator -avd <name> -no-snapshot-load &` → `adb wait-for-device`). If genuinely unavailable, REPORT BLOCKED — do not skip.

- [ ] **Step 2: Run the A2UI checklist Android spec on-device**

Run: `npm run test:android -- a2ui-checklist` (or `npx vitest run --config vitest.android.config.ts tests/android/a2ui-checklist.spec.ts`)
Expected: PASS — the checklist custom-message surface renders on-device via the new `hasSurface` path (live and, where the spec reloads, resume).

- [ ] **Step 3: (Recommended) Run the broader Android a2ui subset**

Run: `npx vitest run --config vitest.android.config.ts tests/android/a2ui-phase4.spec.ts tests/android/a2ui-phase6.spec.ts`
Expected: PASS — broader custom-message surface coverage on-device.

- [ ] **Step 4: Record the on-device result**

No commit required unless a spec header note is added. If any Android spec's header states on-device status, update it to reflect the confirmed pass (as done for other specs in this repo).

---

## Notes for the implementer

- **No changes to `CustomMessage.tsx`, `MessageList.tsx`, or `SurfaceRuntime`.** They already consume `hasSurface` / factory-gate. If you find yourself editing them, re-read the spec — the whole point is that the surface machinery is unchanged.
- **Order matters only for safety, not correctness of intermediate states.** After Task 1 (with `builtins.tsx` still present) both live and resume still render — the live path just prefers `hasSurface` over the (still-present) registration. Task 3's deletion is only safe once Tasks 1 and 2 both land.
- **Factory-less custom messages** keep the `[custom: type]` fallback (`hasSurface:false` → `getMessageRenderer` returns undefined → fallback). No behavior change for them.
