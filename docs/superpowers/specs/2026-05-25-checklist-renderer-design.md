# Checklist Renderer + Interactive Custom-Entry Mechanism — Design

**Status:** Approved for implementation planning.
**Date:** 2026-05-25
**Related:** [`2026-05-21-extension-custom-ui-prd-sketch.md`](../explorations/2026-05-21-extension-custom-ui-prd-sketch.md) (problem statement and design space)

## Summary

Ship the first built-in custom-message renderer (`checklist`) and the cross-thread interactivity mechanism it needs. Validates option E (built-in renderer library) from the PRD sketch for one concrete use case, and establishes the wire protocol for any future interactive custom-entry types (forms, buttons, polls, etc.).

Three deliverables:

1. **Built-in `<Checklist>` React renderer**, registered for customType `"checklist"`.
2. **Generic interactive-custom-entry wire protocol** — a new main → worker Pi RPC event that round-trips taps to the extension that emitted the entry.
3. **Two extension changes:** the existing `todo` extension emits read-only checklist entries; a new sample `sample-checklist` extension demonstrates user-interactive lists.

## Goals

- Replace the current dead-infrastructure fallback (`[custom: todo_list]` + JSON dump) with a real, mobile-friendly checklist component for the `todo` extension's data.
- Provide a generic mechanism by which any custom-entry renderer can route user actions back to the registering extension, without requiring renderer code to cross the worker/main boundary (so option A "function serialization" stays off-limits, per the PRD).
- Scope the interactivity per-checklist-instance: the `todo` extension's lists stay agent-only (read-only); the sample extension's lists are user-tappable.
- Stay within the existing extension-loader and Pi RPC architecture — no forking of upstream `ExtensionAPI`, no new worker process.

## Non-goals

- A complete built-in renderer library (forms, tables, cards, etc.). Just `checklist` for now.
- A JSON element-tree DSL (option B in the PRD). Deferred until we have evidence one is needed.
- Function serialization for renderers (option A). Stays off-limits regardless of trust model.
- Editor render-prop / Adaptive Cards / iframe sandboxing. Not on this surface.
- Optimistic UI for tap responses. The UI waits for a new `appendEntry` event to update visible state.
- Resource isolation between extensions, rate-limiting `appendEntry` calls, or sandboxing of handler-emitted entries. See [§ Security posture](#security-posture).

## Architecture

Four pieces, each with a single responsibility:

```
┌─────────────────────────────────────────────────────────────────────┐
│ Worker (extension runtime)                                          │
│                                                                     │
│   ┌─────────────────┐    wraps     ┌──────────────────────────┐    │
│   │ Extension       │◄─────────────│ pi-wrapper (per ext)     │    │
│   │ factory(piWrap) │              │ • injects ext name into  │    │
│   └────────┬────────┘              │   appendEntry payloads   │    │
│            │                       │ • records ext name → fn  │    │
│            │ piWrap.appendEntry    │   in dispatcher map      │    │
│            │ piWrap.onCustomEntryAction                       │    │
│            ▼                                                        │
│   ┌─────────────────┐                                              │
│   │ Action          │◄────── custom_entry_action  ────────────┐    │
│   │ dispatcher map  │        Pi RPC event (NEW)               │    │
│   │ extName → fn    │                                          │    │
│   └─────────────────┘                                          │    │
└────────────────────────────────────────────────────────────────│────┘
                                                                 │
┌────────────────────────────────────────────────────────────────│────┐
│ Main thread (UI)                                               │    │
│                                                                │    │
│   ┌──────────────────┐   gets kind:"custom" entries            │    │
│   │ ChatView         │                                         │    │
│   └─────┬────────────┘                                         │    │
│         ▼                                                       │    │
│   ┌──────────────────┐    lookup    ┌─────────────────────┐    │    │
│   │ <CustomMessage>  │─────────────►│ renderer registry   │    │    │
│   └─────┬────────────┘              │ "checklist" →       │    │    │
│         ▼                           │   <Checklist/>      │    │    │
│   ┌──────────────────┐              └─────────────────────┘    │    │
│   │ <Checklist>      │  on tap, sendCustomEntryAction(...) ────┘    │
│   │  (NEW)           │                                              │
│   └──────────────────┘                                              │
└─────────────────────────────────────────────────────────────────────┘
```

## Components

### `src/agent/extension-host.ts` — NEW (per-extension `pi` wrapper)

Small module with one exported function and one dispatcher:

```ts
export function wrapPiForExtension(
  extensionName: string,
  pi: ExtensionAPI,
): ExtensionAPI;

export function dispatchCustomEntryAction(
  extensionName: string,
  event: { subKey: string; action: string; payload: unknown; entryId: string },
): void;
```

`wrapPiForExtension` returns a shallow clone (or `Proxy`) of `pi` with two methods overridden:

- **`appendEntry(customType, data)`** — if `data.handlerSubKey` is set, the wrapper injects `data.__pidroidExt = extensionName` before forwarding to upstream `pi.appendEntry`. This is how the main-side renderer later knows which extension owns the entry. **`__pidroidExt` is a reserved field name**: any value the extension sets on it is overwritten by the wrapper without warning. The double-underscore prefix and reserved-name policy keep this from being a footgun in practice.
- **`onCustomEntryAction(fn)`** — new method, records `extensionName → fn` in a module-scoped Map. Last-write-wins on re-registration with a `console.warn` (matches the existing `registerMessageRenderer` convention).
- **`registerMessageRenderer(customType, fn)`** — overridden to log `console.warn("[pidroid] pi.registerMessageRenderer is a no-op in PiDroid (extension <name>, customType '<customType>'). PiDroid uses built-in main-thread renderers; see Compatibility section of the checklist design spec.")` and then drop the registration. The upstream signature exists on the wrapped `pi` because it's inherited from upstream's `ExtensionAPI`; without an override, extensions that call it would fail silently.

All other `pi` methods pass through unchanged.

The default extensions loader (`src/extensions-default/index.ts`) is the only call site — it already knows each extension's name when iterating the registry. One line changes per registration: `factory(pi)` → `factory(wrapPiForExtension(name, pi))`.

### `src/pi-rpc/types.ts` — new wire event

One new variant added to the existing `PiRpcEvent` discriminated union:

```ts
| {
    type: "custom_entry_action";
    entryId: string;          // for traceability/debug only
    extensionName: string;    // resolved by main from the entry's __pidroidExt
    handlerSubKey: string;    // resolved from data.handlerSubKey
    action: string;           // e.g. "toggle"
    payload: unknown;         // e.g. { itemId: 2 }
  }
```

Plus a thin client helper `piRpc.sendCustomEntryAction(...)` so `<Checklist>` doesn't reach into the RPC client internals directly.

The receiving side in `src/agent/pi-rpc-server.ts` adds one switch case that calls `extensionHost.dispatchCustomEntryAction(extensionName, { subKey, action, payload, entryId })`.

### `src/ui/renderers/Checklist.tsx` — NEW

Pure presentational React component. Data shape it consumes:

```ts
interface ChecklistData {
  items: Array<{ id: string | number; text: string; done: boolean }>;
  title?: string;                  // optional header
  handlerSubKey?: string;          // present → potentially interactive
  __pidroidExt?: string;           // injected by host wrapper
}
```

Renders:

- A header row (title + `"3/5 done"` count) when `title` is set or `items.length > 0`.
- One row per item: a real `<input type="checkbox">` (44px touch target — matches the existing `ToolCallBlock` button minHeight), text with strikethrough when `done`.
- Interactivity gating: checkbox is **enabled** iff both `handlerSubKey` and `__pidroidExt` are set. **Disabled** otherwise (read-only — visually shows state, can't be toggled).
- On change (when enabled): calls `piRpc.sendCustomEntryAction({ entryId, extensionName, handlerSubKey, action: "toggle", payload: { itemId } })`.

Theme tokens only (`var(--fg)`, `var(--accent)`, `var(--border)`) — no inline colors that fight dark mode. Malformed data (missing or non-array `items`) renders an empty list with a single warning row + console.warn — localized fallback, doesn't fall through to `<CustomMessage>`'s JSON fallback.

### `src/ui/renderers/builtins.ts` — NEW

A single module that runs once at app boot (imported from `App.tsx` at module top-level for its side effect):

```ts
import { registerMessageRenderer } from "../message-renderer-registry";
import { Checklist } from "./Checklist";

registerMessageRenderer("checklist", (data) => (
  <Checklist {...(data as ChecklistData)} />
));
```

This pattern lets future built-in renderers register here without further touching `App.tsx`.

### `src/extensions-default/todo.ts` — surgical change

After each state-changing action (`add`, `toggle`, `clear`), add:

```ts
pi.appendEntry("checklist", {
  items: todos.map((t) => ({ id: t.id, text: t.text, done: t.done })),
  title: "Todos",
  // no handlerSubKey → static, read-only checklist
});
```

No call to `pi.onCustomEntryAction`. The `list` (read) action is unchanged — no new entry. The `WidgetSlot` widget above the editor stays as-is (it serves the "live current state" UX; chat entries serve the "state at this point in history" UX).

### `src/extensions-default/sample-checklist.ts` — NEW

Provides slash command `/checklist <comma-separated items>`. Maintains an in-memory `Map<subKey, items>`. Registers one handler via `pi.onCustomEntryAction(fn)` that routes by `event.subKey`.

```ts
const lists = new Map<string, ChecklistItem[]>();

pi.onCustomEntryAction(({ subKey, action, payload }) => {
  const items = lists.get(subKey);
  if (!items) return;
  if (action === "toggle") {
    const item = items.find(i => i.id === (payload as { itemId: number }).itemId);
    if (item) item.done = !item.done;
    pi.appendEntry("checklist", {
      items: [...items],
      handlerSubKey: subKey,
      title: subKey,
    });
  }
});

pi.registerCommand("checklist", {
  handler: async (args) => {
    const subKey = `list-${Date.now()}`;
    const items = parseItems(args).map((text, i) => ({ id: i + 1, text, done: false }));
    lists.set(subKey, items);
    pi.appendEntry("checklist", { items, handlerSubKey: subKey, title: subKey });
  },
});

pi.on("session_start", async (_evt, ctx) => reconstructLists(ctx));
pi.on("session_tree", async (_evt, ctx) => reconstructLists(ctx));
```

Reconstruction (`reconstructLists`) scans `ctx.sessionManager.getBranch()` for custom entries whose `customType === "checklist"` and `data.__pidroidExt === "sample-checklist"`, rebuilding `lists` from the latest entry per `subKey`. Matches the pattern already used in `todo.ts:61` for tool-result reconstruction.

## Data flow

### Registration (extension load → wired up)

```
worker boot → for each (name, factory) in extension registry:
  factory(wrapPiForExtension(name, pi))
    └─► extension calls pi.onCustomEntryAction(fn) once
          └─► host records "sample-checklist" → fn in dispatcher map
```

### Emit (extension → chat history)

```
extension calls pi.appendEntry("checklist", { items, handlerSubKey: "list-1" })
  └─► wrapper injects __pidroidExt: "sample-checklist"
        └─► forwards to upstream pi.appendEntry
              └─► SessionManager.appendCustomEntry (intercepted, pi-rpc-server.ts:204)
                    └─► sendEvent { type: "custom_entry_appended", entryId, customType, data }
                          └─► [main] ChatView pushes kind:"custom" ChatEntry
                                └─► <CustomMessage> looks up "checklist" → <Checklist>
                                      └─► renders enabled checkboxes
                                          (handlerSubKey + __pidroidExt both present)
```

Read-only flow (todo extension): identical, except `handlerSubKey` is absent → wrapper does not inject `__pidroidExt` → `<Checklist>` renders disabled checkboxes.

### Tap round-trip

```
[main] user clicks checkbox in <Checklist>
  └─► piRpc.sendCustomEntryAction({ entryId, extensionName, handlerSubKey,
                                    action: "toggle", payload: { itemId: 2 } })
        └─► postMessage { type: "custom_entry_action", ... } to worker
              └─► [worker] pi-rpc-server dispatcher:
                    extensionHost.dispatchCustomEntryAction(extensionName, event)
                      └─► looks up "sample-checklist" → fn
                            └─► fn({ subKey, action: "toggle", payload, entryId })
                                  └─► extension mutates items, calls
                                      pi.appendEntry("checklist", { ...newState, handlerSubKey })
                                        └─► (back to Emit flow — new entry appears)
```

User-visible: tap → a fresh checklist entry appears below with the updated state. The previous entry stays in history (its checkbox still shows the old state — intentional snapshot semantics).

### Persistence / reload behavior

When a session reloads, custom entries replay from JSONL **before** extensions finish re-registering handlers. Behaviors:

- **Read-only checklists** (no `handlerSubKey`): render correctly immediately. No race.
- **Interactive checklists** (with `handlerSubKey`): may render before the dispatcher map is populated. Checkboxes are **enabled regardless**. If the user taps before the handler is ready, the action arrives at the worker, the dispatcher finds no entry, logs `console.warn("[pidroid] no custom_entry_action handler for extension '<name>'")` and drops. User can re-tap.
- **Stale-snapshot semantics:** tapping an OLD entry mid-conversation is treated identically to tapping a current one — the extension's handler mutates current state and emits a new entry. The old entry doesn't visually update.
- **Lists reconstruction:** the sample extension rebuilds its in-memory `lists` Map from session history on `session_start`. By the time the reload race window closes, all historical lists are live again.

## Error handling

| Failure | Where caught | Behavior |
|---|---|---|
| `custom_entry_action` for an extension with no registered handler | `pi-rpc-server.ts` dispatcher | `console.warn` + drop. No reply to main. |
| Handler throws synchronously or rejects | Dispatcher wraps in try/catch | Log error with extension name + action; do not propagate. UI does not learn that the tap failed. |
| Extension emits `appendEntry("checklist", data)` with malformed `data` | `<Checklist>` itself | Render empty list with a single warning row + `console.warn`. Localized; does not fall through to `<CustomMessage>`'s JSON fallback. |
| `__pidroidExt` missing but `handlerSubKey` present | `<Checklist>` | Render disabled (read-only). `console.warn` — indicates a PiDroid bug (host wrapper didn't fire), not an extension bug. |
| Extension calls `pi.onCustomEntryAction` more than once | Host wrapper | Last-write-wins. `console.warn` on re-registration. |
| Tap fires before any handler is registered (reload race) | Worker dispatcher | Same as "no handler" row. User can re-tap. |
| `piRpc.sendCustomEntryAction` called in a context with no RPC client | `piRpc` helper | Throw — indicates a wiring bug. (Test stubs inject a recording client.) |

### Explicit non-goals for v1 error handling

- **No optimistic UI on the main side.** The checkbox only updates when a new entry arrives from the worker. Simpler; avoids divergence. Pi RPC over `MessageChannel` is sub-frame in practice.
- **No retry logic.** Lost messages aren't expected; user re-taps if it ever happens.
- **No tap-action timeout.** Useful only with optimistic UI or a processing indicator, neither of which is in scope. Long-running or hung handlers are a worker-isolation concern — see below.

## Security posture

Extensions are **not implicitly trusted**, but resource isolation between extensions is out of scope for this design. The current single-worker, bundled-only extension model means a misbehaving extension can already wedge the worker through any number of channels (tools, OPFS writes, infinite event handlers). This design does not regress that posture but also does not improve it.

When PiDroid grows user-installed extensions, the broader sandbox question (process or isolate isolation, rate-limiting `appendEntry` calls, validating handler-emitted entries for spam/size, etc.) needs its own design pass. This surface inherits whatever isolation lands there.

The cross-thread wire format itself is safe: only structured-clonable data crosses; no code execution from extension side reaches the main thread (function serialization, option A in the PRD, remains off-limits).

## Compatibility with upstream Pi

This design touches three layers; their compatibility postures differ.

### Data layer — aligned

Upstream's `pi.appendEntry(customType, data)` writes a structured-clone-safe payload to the session JSONL. We use the same call, same storage. The `handlerSubKey` and `__pidroidExt` fields live on the data payload, not on the API surface; upstream wouldn't notice them. An upstream tool that consumes session history would see PiDroid's `checklist` entries as opaque custom-type data — readable but uninterpreted.

### Renderer layer — diverged (by necessity)

Upstream's `pi.registerMessageRenderer(customType, fn)` takes a function that returns a `Component` (TUI render + `handleInput`). Functions don't cross postMessage, so PiDroid can't accept renderers from extensions and execute them on the main thread (see the PRD's analysis of option A, function serialization). Our equivalent is a main-thread-only registry of built-in React renderers.

Implications:

- PiDroid's `pi.registerMessageRenderer` (the upstream API surface, still present on the wrapped `pi` because it's inherited from upstream) is currently a no-op. **Add `console.warn` when an extension calls it**, with a message explaining that PiDroid uses a built-in renderer library rather than extension-shipped renderers. Cost: one log line; benefit: extensions silently failing this call today get an actionable warning tomorrow.
- An upstream extension that registers its own custom-type renderer + emits `appendEntry` will see its data render as the `<CustomMessage>` JSON fallback in PiDroid (no built-in renderer for that customType). Read-only by default. Not broken, just unrendered.

### Action-handling layer — no upstream analog

Upstream binds interactivity to the rendered `Component` instance via `handleInput(data: string)` (raw keystrokes, focus-driven). PiDroid's `pi.onCustomEntryAction(fn)` is a new method with no upstream equivalent — handler is bound to the extension, not to a Component instance, dispatched via Pi RPC from main → worker.

These differ fundamentally, not incidentally:

1. Upstream has no cross-thread boundary; we do.
2. Their input unit is "keystroke when focused"; ours is "DOM event when tapped".
3. Their handler is per-Component-instance (one per render call); ours is per-extension (better fit for dynamic `subKey`-distinguished lists).

Implications:

- **A PiDroid extension calling `pi.onCustomEntryAction` will throw `TypeError` on upstream Pi.** The method doesn't exist there. Extensions targeting both runtimes need to feature-detect (`if (typeof pi.onCustomEntryAction === "function")`).
- We deliberately do **not** namespace this as `pi.pidroid.onCustomEntryAction`. Reasons: (a) keeps the API ergonomic for the PiDroid-first case which is the only current consumer; (b) namespacing implies cross-runtime portability we're not committing to here; (c) we can add such namespacing later non-breakingly if the cross-runtime story matures.
- The `todo` extension changes in this design (emitting read-only `checklist` entries) work on upstream Pi as a data-side-only addition. Upstream sees the entries as opaque custom data; users see the existing terminal todo rendering. No behavior change on upstream because there's no built-in `checklist` renderer there.

### Summary

This is PRD open question #5's answer: **no source compatibility on the renderer or interactivity layer; data-layer carriage is unchanged.** Extensions written for one runtime won't work on the other in their interactive aspects without explicit feature detection. The `todo` extension specifically is dual-runtime-safe because its PiDroid-specific behavior is purely additive at the data layer.

## Testing

Three layers per [`docs/dev/test-infrastructure.md`](../../dev/test-infrastructure.md). Android **is** required because the host wrapper sits in `src/agent/**`.

### Unit (vitest, Node env)

| File | Coverage |
|---|---|
| `tests/extension-host.test.ts` (NEW) | `wrapPiForExtension` auto-tags `__pidroidExt` when `handlerSubKey` is set (and overwrites any extension-set value); pass-through for all other methods; `onCustomEntryAction` records under extension name; re-registration last-write-wins + warns; dispatcher routes to right handler; unknown extension drops + warns; handler-throw doesn't crash dispatcher. **Scoping isolation**: register handlers for `"ext-a"` and `"ext-b"` both using `subKey: "shared-name"`; assert events route to the right extension only. **`registerMessageRenderer` no-op**: calling it warns once with extension name + customType and does not affect rendering. |
| `tests/checklist.test.tsx` (NEW) | Renders items, count badge, title; strikethrough when done; checkbox **disabled** when `handlerSubKey` OR `__pidroidExt` is missing; **enabled** only when both present; tap on enabled checkbox calls `piRpc.sendCustomEntryAction` with correct args; malformed data renders empty list + warning row. |
| `tests/pi-rpc-custom-entry-action.test.ts` (NEW) | Wire encoding/decoding of the new `custom_entry_action` event variant; round-trip through the test harness following `tests/pi-rpc-custom-entry.test.ts` pattern (wire-shape bug class). |
| `tests/sample-checklist.test.ts` (NEW) | Slash command parses items; emits initial entry with `handlerSubKey`; toggle dispatch mutates the right item; emits new entry after toggle; reload reconstruction from `getBranch()` rebuilds `lists` Map for multiple subKeys. |
| `tests/todo.test.ts` (EXISTING — extend) | `add` / `toggle` / `clear` emit a `checklist` `appendEntry` with items snapshot and **no** `handlerSubKey`. `list` does not emit. |

### Playwright E2E

| File | Coverage |
|---|---|
| `tests/e2e/checklist-interactive.spec.ts` (NEW) | User runs `/checklist a, b, c`, interactive checklist appears, user clicks "b", new entry appears with "b" toggled. Round-trip is real (Pi RPC over MessageChannel, not mocked). **Plus:** historical-snapshot assertion — scroll back to original entry, tap one of its checkboxes, assert new entry appears with latest state mutated but the historical entry's visible checkboxes unchanged. |
| `tests/e2e/checklist-readonly.spec.ts` (NEW) | Agent runs todo tool (via `PIDROID_MOCK_LLM=1` scripted response); assert `checklist` entry renders with disabled checkboxes that don't respond to clicks. |
| `tests/e2e/checklist-reload-journey.spec.ts` (NEW — journey) | (1) Run `/checklist groceries: milk, eggs, bread` AND `/checklist work: review pr, deploy` (same extension, multiple subKeys). (2) Toggle items in both — assert each toggle hits the right list. (3) Reload the session. (4) Assert both lists reconstructed. (5) Tap items in both old lists post-reload, assert new entries appear with right state. **Plus:** mixed-extension assertion — `todo` extension's read-only checklist coexists in the same session without taps cross-routing. |

### Android emulator

`npm run test:android:bash` minimum because the host wrapper lives in `src/agent/**` and the new event exercises `postMessage` main → worker (historically painful on Android WebView).

| File | Coverage |
|---|---|
| `tests/android/checklist-interactive.spec.ts` (NEW) | Same scenario as the Playwright interactive spec, running against the real WebView on the emulator. Confirms the round-trip works through real Tauri-IPC plumbing. |

If the Android suite is unavailable when the work is in flight, **report blocked** — do not silently skip (per AGENTS.md).

### Bug-shape coverage

Cross-checked against `docs/dev/test-infrastructure.md` § "Common bug shapes":

- **Wire-shape mismatches** — covered by `pi-rpc-custom-entry-action.test.ts` + TypeScript drift detection via `src/pi-rpc/types.ts`.
- **Persistence cycle gaps** — covered by `sample-checklist.test.ts` reload reconstruction + `checklist-reload-journey.spec.ts`.
- **Worker-restart gaps** — covered by the reload journey (real worker restart in a real WebView).
- **Re-apply path gaps** — N/A here (no undo/redo touched).

## Open questions deferred

- Should re-tapping an OLD (historical) entry trigger any visual differentiation (e.g. "this is a snapshot, your tap affects the latest state")? V1: no special treatment.
- Should the `todo` tool's `ToolCallBlock` collapse-by-default when a `checklist` entry follows it (reduce chat clutter)? V1: no change — both render, tool block already collapses on its own UX.
- Should there be a way for an extension to update an existing entry in-place (rather than always appending a new snapshot)? Worth a separate design when a use case emerges that needs it.

## File map

NEW files:
- `src/agent/extension-host.ts`
- `src/ui/renderers/Checklist.tsx`
- `src/ui/renderers/builtins.ts`
- `src/extensions-default/sample-checklist.ts`
- `tests/extension-host.test.ts`
- `tests/checklist.test.tsx`
- `tests/pi-rpc-custom-entry-action.test.ts`
- `tests/sample-checklist.test.ts`
- `tests/e2e/checklist-interactive.spec.ts`
- `tests/e2e/checklist-readonly.spec.ts`
- `tests/e2e/checklist-reload-journey.spec.ts`
- `tests/android/checklist-interactive.spec.ts`

MODIFIED files:
- `src/pi-rpc/types.ts` — add `custom_entry_action` event variant
- `src/pi-rpc/client.ts` — add `sendCustomEntryAction` helper
- `src/agent/pi-rpc-server.ts` — handle inbound `custom_entry_action`
- `src/extensions-default/index.ts` — wrap each factory's `pi` with `wrapPiForExtension`
- `src/extensions-default/todo.ts` — emit `checklist` `appendEntry` on state-changing actions
- `src/App.tsx` — import `src/ui/renderers/builtins.ts` for side effect at boot
- `tests/todo.test.ts` — assert new `appendEntry` calls from todo extension
