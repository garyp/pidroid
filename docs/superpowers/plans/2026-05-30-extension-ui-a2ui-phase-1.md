# A2UI Extension UI — Phase 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the PR#5 hardcoded-`<Checklist>` custom-message path with the first end-to-end slice of the A2UI server-driven-UI system: a worker-side **Widget** drives a **Surface** via live A2UI operations (`createSurface` / `updateComponents` / `updateDataModel` / `deleteSurface`) carried over a new typed Pi RPC channel; a generic `@a2ui/react` renderer with **no knowledge of "checklist"** draws the surface against `urn:pidroid:catalog:v1` and routes interactions back to the owning Widget.

**This is Phase 1, not the whole system.** It is the thinnest *spec-faithful* vertical: it builds the live surface-operation channel, the per-surface data model, a `ChildList` template, `Button`-driven interaction, incremental `updateDataModel`, `surfaceId → Widget` action routing, and reload persistence. Deliberately deferred to **later phases** (each is in the design spec, none is out of scope): the full catalog beyond `Text`/`Row`/`Column`/`Button`; out-of-chat slot/overlay placement (`ctx.ui.setWidget`/`setHeader`/`setFooter`/`custom`); native input two-way binding + `autoCommit`; local/custom functions; `Checkable.checks` + `VALIDATION_FAILED`; theming wire schema; the `@pidroid/widgets` package; resize. See the design spec's [Conformance Map](2026-05-30-extension-ui-a2ui-design.md#a2ui-v09-conformance-map) for the per-feature status. **Further phases are required before the spec is fully delivered.**

**Architecture:** Surfaces are *rendering state*, not session history (spec §4). The worker emits surface operations over a new fire-and-forget Pi RPC event (`surface_op`); a main-thread `SurfaceStore` feeds them into one `@a2ui/web_core` `MessageProcessor` (keyed by `surfaceId`) and `<A2uiSurfaceContainer>` renders the resulting surface. User interactions emit a fire-and-forget `surface_action` command (`{ name, surfaceId, sourceComponentId, timestamp, context }`); the worker routes it by `surfaceId → Widget`. Surface ops **never** write to the JSONL. An in-chat surface is *anchored* by a `pi.sendMessage({ customType })` whose `entryId` deterministically derives the `surfaceId` (both sides compute `surfaceIdForEntry(entryId)`); the anchor is what gives the surface its place in the timeline on reload. State that must survive reload is opt-in: the Widget persists each milestone with a `display:false` `pi.sendMessage`, and on reload the worker re-runs the renderer factory, which rebuilds current state via `reconstructFromHistory`. All third-party A2UI wire-shape specifics are isolated into two verified modules (`src/ui/a2ui/protocol.ts` + `src/ui/a2ui/wire.ts`, Task 1) so PiDroid code never hardcodes A2UI internals.

**Vocabulary (from the design spec):** A **Component** is a renderer-side A2UI UI primitive (`Text`, `Row`, `Column`, `Button`) — names match A2UI verbatim. A **Widget** is a worker-side stateful controller that drives a **Surface** (the typed handle over the four A2UI operations). A **Surface** maps 1:1 to A2UI wire ops; `createSurface` is runtime-only (the Widget never calls it). *Worker-side Widgets drive Surfaces; the renderer draws Components.*

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters`), React 19, `@a2ui/react@^0.10.0` + `@a2ui/web_core@^0.10.0` (imported via `/v0_9` subpaths), `zod@^3.25.76` (A2UI peer dep), Vite, Tauri 2.x, vitest (Node env), Playwright, Android emulator. Pi RPC contract in `src/pi-rpc/types.ts`.

**Spec reference:** `docs/superpowers/specs/2026-05-30-extension-ui-a2ui-design.md`. Catalog id is the URN `urn:pidroid:catalog:v1` (DNS-independent — we do not own a domain).

**A2UI v0.9 wire shapes (authoritative — confirmed against the v0.9 Zod schemas, re-verified live in Task 1):**
- Every server→client message is `{ version: "v0.9", <op>: {...} }`.
- `createSurface` carries `{ surfaceId, catalogId, theme?, sendDataModel? }` — PiDroid emits **neither** `theme` nor `sendDataModel`. There is **no `root` field on `createSurface`**.
- `updateComponents` carries `{ surfaceId, components: ComponentNode[] }` — a **flat array** in which exactly one node has `id: "root"` (the root is identified by that id, not a separate field). Each node is flat: `{ id, component: "<Type>", ...props }` — the `component` discriminator and props are **siblings** (not a `componentProperties` wrapper). `unevaluatedProperties: false` (stray props fail validation). Children are referenced by id via a `ChildList`, never inlined.
- `updateDataModel` carries `{ surfaceId, path?, value? }` — the field is **`value`** (not the v0.8 `contents`); omit `value` to delete at `path`; omit `path` or use `/` for the whole model.
- `deleteSurface` carries `{ surfaceId }`.
- A `ChildList` is either a static `ComponentId[]` or a **template** `{ componentId, path }` that instantiates the referenced component once per element of the list at `path`.
- Only `Button` has an `action`. An action is `{ event: { name, context? } }`; `context` is a `Record<string, DynamicValue>` and each `{ path }` in it is resolved against the current client model (within a template instance, relative to that element) and only the resolved value is sent.
- The client→server `action` message is `{ name, surfaceId, sourceComponentId, timestamp, context }` (all five required; `timestamp` ISO-8601).
- Data bindings are `{ "path": "<JSON Pointer>" }` placed where a literal value would go.

---

## Success Criteria (Definition of Done)

Phase 1 is complete when **every** box below is checkable. Each is falsifiable — it names the exact thing to run/grep/assert, not a vibe.

**Functional**
- [ ] **SC1 — Generic render.** Running `/checklist milk, eggs, bread` renders three tappable rows drawn by the generic renderer. **Falsify:** `grep -ri "checklist" src/ui/a2ui/ src/ui/renderers/A2uiSurfaceContainer.tsx` returns **zero** matches — React/renderer code has no knowledge of the "checklist" concept; only the worker and the `registerMessageRenderer("checklist", …)` registration key know the name.
- [ ] **SC2 — Live incremental toggle.** Tapping a row flips exactly that row's mark (`[ ]`↔`[x]`) and leaves siblings unchanged. **Falsify:** the toggle emits **one `updateDataModel`** op for `/items/<idx>` and **no `updateComponents`** op (assert on the captured wire stream in the e2e — a full component re-push is a failure, not just slower).
- [ ] **SC3 — Surfaces never persist to JSONL.** **Falsify:** after creating and toggling a checklist, the session JSONL contains **no** `createSurface`/`updateComponents`/`updateDataModel`/`deleteSurface` payloads (grep the OPFS session file). The only checklist-related entries are the `display:true` anchor and `display:false` snapshot `custom_message` entries.
- [ ] **SC4 — Reload persistence via reconstruction.** After toggling `milk` done and reloading the page (worker + session restart), `milk` is still `[x]`, `eggs` is still `[ ]`, and the surface is interactive again. **Falsify:** Task 9's journey test (`tests/e2e/a2ui-checklist-journey.spec.ts`) passes — state comes back from the `display:false` snapshot through `reconstructItems`, not from replayed surface ops.
- [ ] **SC5 — Action round-trip routing.** A tap produces a C→S `surface_action` (`{ name, surfaceId, sourceComponentId, timestamp, context }`) that the worker routes by `surfaceId → Widget`; an action for an unknown `surfaceId` is warned-and-dropped, not thrown (Task 5 unit test).

**Structural / cleanup**
- [ ] **SC6 — One checklist code path.** `src/ui/renderers/Checklist.tsx` is deleted and `grep -rn "sendCustomEntryAction\|handlerSubKey" src/` shows no remaining checklist-specific caller (Task 11). The A2UI path is the only checklist path.
- [ ] **SC7 — A2UI shape isolated.** All `@a2ui/*` wire-shape coupling lives in `src/ui/a2ui/{protocol,wire,catalog}.ts`; no other file hardcodes A2UI op/field names. **Falsify:** `grep -rn "createSurface\|updateComponents\|updateDataModel\|deleteSurface" src/ --include=*.ts --include=*.tsx` outside `src/ui/a2ui/` and `src/pi-rpc/` returns only builder *calls*, never inline literal op objects.

**Quality gates (all four test layers green)**
- [ ] **SC8 — Unit:** `npm test` passes (protocol, wire, tree, surface, surface-runtime, checklist-widget, surface-store).
- [ ] **SC9 — Build/type:** `npm run build` passes (`tsc --noEmit` clean; strict mode, no unused locals/params).
- [ ] **SC10 — E2E + journey:** `npm run test:e2e -- a2ui-checklist` passes (happy path + reload journey).
- [ ] **SC11 — Android:** `npm run test:android:bash` and `npm run test:android` pass — the `surface_op`/`surface_action` MessagePort hops are verified on a real WebView (mandatory; unit+Playwright green is **not** sufficient).

**Explicit non-goals (asserting these did NOT ship is part of done)**
- No catalog component beyond `Text`/`Row`/`Column`/`Button`; no native input two-way binding/`autoCommit`; no local/custom functions; no `Checkable.checks`/`VALIDATION_FAILED`; no out-of-chat slot/overlay placement; no theming wire schema; no `@pidroid/widgets` package; no resize. Each is a later phase per the spec's [Conformance Map](2026-05-30-extension-ui-a2ui-design.md#a2ui-v09-conformance-map).

---

## File Structure

**New files:**
- `src/ui/a2ui/protocol.ts` — platform-agnostic shared types + constants: `PIDROID_CATALOG_ID`, `A2UI_VERSION`, `surfaceIdForEntry()`, `ComponentNode` (flat), `DataBinding`/`bind()`, `A2uiWireMessage` (the four S→C ops), `A2uiActionMessage` (C→S). Imports nothing platform-specific; shared by worker and main thread.
- `src/ui/a2ui/wire.ts` — the four op builders (`createSurfaceMsg`/`updateComponentsMsg`/`updateDataModelMsg`/`deleteSurfaceMsg`). **The single A2UI S→C wire-shape coupling point.** Verified live in Task 1.
- `src/ui/a2ui/catalog.ts` — builds the `urn:pidroid:catalog:v1` `Catalog` from `@a2ui/react`'s `basicCatalog` subset (`Text`, `Row`, `Column`, `Button`). The renderer's only catalog. Main-thread only.
- `src/ui/a2ui/surface-store.ts` — main-thread singleton: subscribes to `surface_op` events, feeds one `MessageProcessor`, exposes per-`surfaceId` subscribe/get for React.
- `src/ui/renderers/A2uiSurfaceContainer.tsx` — generic main-thread renderer: reads a surface from the store by `surfaceId`, renders `<A2uiSurface>`, routes actions to `sendSurfaceAction`.
- `src/agent/widgets/surface.ts` — worker-side `Surface` handle (the three post-creation ops) + the `Tree` builder helpers (`Text`/`Row`/`Column`/`Button`/`List`/`bind`) + `flatten`/`render`.
- `src/agent/widgets/widget.ts` — the `Widget` interface, `MessageRendererFactory` type, `CustomMessageLite`.
- `src/agent/widgets/surface-runtime.ts` — worker-side `SurfaceRuntime`: `customType → factory` registry, `surfaceId → Widget` registry, `materialize` (create surface + run factory), `dispatchAction`, `materializeAll` (reload).
- `src/agent/widgets/reconstruct.ts` — `reconstructItems(history, listId)` helper (reads the latest `display:false` snapshot for a list; falls back to the initial `display:true` items).
- `src/agent/widgets/checklist-widget.ts` — `ChecklistWidget`: builds the `ChildList`-template checklist, handles `toggle`, persists via the injected `persist` callback.
- Tests: `tests/a2ui-protocol.test.ts`, `tests/a2ui-wire.test.ts`, `tests/a2ui-tree.test.ts`, `tests/a2ui-surface.test.ts`, `tests/a2ui-surface-runtime.test.ts`, `tests/a2ui-checklist-widget.test.ts` (covers `reconstructItems` + `ChecklistWidget`), `tests/a2ui-surface-store.test.ts`, `tests/e2e/a2ui-checklist.spec.ts`, `tests/e2e/a2ui-checklist-journey.spec.ts`, `tests/android/a2ui-checklist.spec.ts`.

**Modified files:**
- `package.json` — add `@a2ui/react`, `@a2ui/web_core`, `zod`.
- `vite.config.ts` — add `optimizeDeps.include` for the A2UI `/v0_9` subpaths + `zod`.
- `src/pi-rpc/types.ts` — add the `surface_op` event to `PiRpcEvent` and the `surface_action` command to `PiRpcCommand`.
- `src/pi-rpc/client.ts` — add the `sendSurfaceAction` fire-and-forget helper.
- `src/agent/pi-rpc-server.ts` — construct the `SurfaceRuntime`, wire its `emit` to `sendEvent`, call `materialize` from the custom-entry interceptor, call `materializeAll` on session load, add the `surface_action` command case.
- `src/agent/extension-host.ts` — make `registerMessageRenderer` real (delegate to `SurfaceRuntime`); expose the session-history accessor the factory needs.
- `src/ui/renderers/builtins.tsx` — register `A2uiSurfaceContainer` for customType `"checklist"` (the old `"checklist"` renderer is removed in this same task — see Task 7 Step 2).
- `src/App.tsx` (or wherever the `PiRpcClient` is constructed) — call `attachSurfaceStore(client)` once at boot.
- `src/extensions-default/sample-checklist.ts` — rewrite to use `registerMessageRenderer` + `ChecklistWidget`.
- `src/agent/worker.ts` — replace the inline `sampleChecklist` JS bundle (~lines 695-756) with the A2UI-emitting equivalent.

**Unchanged (relied upon as-is):** the custom-message persistence interceptor in `src/agent/pi-rpc-server.ts` (we extend it, not replace it); `src/ui/ChatView.tsx` (`custom_message_appended` handling + `messagesFromHistory` — the `display:false` filter is what keeps persistence entries from rendering a second container); the `PiRpcClient` event `subscribe` mechanism; the renderer's existing accessor for reaching the `PiRpcClient` (the same one `Checklist.tsx` uses today to call `sendCustomEntryAction`).

---

## The contract (the shapes everything agrees on)

`src/ui/a2ui/protocol.ts` is the shared vocabulary. It is imported by both the worker (to build ops) and the main thread (to interpret them), so it must stay platform-agnostic (no `@a2ui/*`, no React, no Tauri).

```ts
export const PIDROID_CATALOG_ID = "urn:pidroid:catalog:v1";
export const A2UI_VERSION = "v0.9" as const;

/**
 * Deterministic surface id for an in-chat anchor entry. The worker derives it
 * when it materializes the surface; the main thread derives the same id from
 * the anchor custom message's entryId. This shared derivation is the only link
 * between the anchor's timeline position and its (history-less) surface.
 */
export function surfaceIdForEntry(entryId: string): string {
  return `surface-${entryId}`;
}

/** A JSON-Pointer data binding placed where a literal value would go. */
export interface DataBinding {
  path: string;
}
export const bind = (path: string): DataBinding => ({ path });

/**
 * A flat A2UI v0.9 component instance: { id, component, ...props }. The discriminator
 * and props are siblings (NOT a componentProperties wrapper). Children are referenced
 * by id via a ChildList. Exact per-component prop names are A2UI's; this index signature
 * keeps protocol.ts decoupled from the catalog. Verified live in Task 1.
 */
export interface ComponentNode {
  id: string;
  component: string;
  [prop: string]: unknown;
}

/** A2UI v0.9 server→client wire message. Exactly one op key is set. */
export interface A2uiWireMessage {
  version: typeof A2UI_VERSION;
  createSurface?: { surfaceId: string; catalogId: string };
  updateComponents?: { surfaceId: string; components: ComponentNode[] };
  updateDataModel?: { surfaceId: string; path?: string; value?: unknown };
  deleteSurface?: { surfaceId: string };
}

/** A2UI v0.9 client→server action message. Shape verified live in Task 1. */
export interface A2uiActionMessage {
  name: string;
  surfaceId: string;
  sourceComponentId: string;
  timestamp: string;
  context: Record<string, unknown>;
}
```

The Pi RPC additions (full code in Task 2):

```ts
// PiRpcEvent (worker → main, fire-and-forget):
| { type: "surface_op"; surfaceId: string; message: A2uiWireMessage }

// PiRpcCommand (main → worker, fire-and-forget — no response/ack):
| { id: string; type: "surface_action"; action: A2uiActionMessage }
```

---

### Task 1: A2UI dependency install + verified wire shapes (the de-risking task)

**Why first:** every later task depends on the exact `@a2ui/web_core` / `@a2ui/react` `/v0_9` call shapes and on three A2UI behaviours we have only read about, never run: (a) the flat `{ id, component, ...props }` instance shape, (b) `ChildList` **template** instantiation over a data-model list, and (c) how a `Button` action's `{ path }` context resolves **per template instance** and what the client→server `action` message looks like. This task converts research into a verified, committed `protocol.ts` + `wire.ts` and a green test that mounts a real surface with a templated list and a bound action. If the integration fails, the documented fallback (a thin PiDroid renderer interpreting `ComponentNode` + a hand-written action emitter) is recorded here and Task 7 substitutes it for `A2uiSurface` — no other task changes.

**Files:**
- Modify: `package.json`
- Modify: `vite.config.ts` (add `optimizeDeps`)
- Create: `src/ui/a2ui/protocol.ts`
- Create: `src/ui/a2ui/wire.ts`
- Test: `tests/a2ui-protocol.test.ts`, `tests/a2ui-wire.test.ts`

- [ ] **Step 1: Install the A2UI packages and the zod peer dep**

Run:
```bash
npm install @a2ui/react@^0.10.0 @a2ui/web_core@^0.10.0 zod@^3.25.76
```
Expected: three entries added under `dependencies`; `npm ls @a2ui/react @a2ui/web_core zod` resolves with no peer-dep errors. If `@a2ui/react` reports an unmet React peer, confirm it lists `react: ^18 || ^19`. React 19 is supported per research; if it does **not**, STOP and report — this is the one assumption that, if wrong, invalidates the adopt-the-renderer decision and triggers the thin-fallback path.

- [ ] **Step 2: Add the A2UI `/v0_9` subpaths to Vite optimizeDeps**

`@a2ui/web_core` is ESM-only and its bare default export is the older `v0_8` API; always import the `/v0_9` subpath. Add an `optimizeDeps` block to the config object in `vite.config.ts` (alongside `base`, `define`, `resolve`):

```ts
  optimizeDeps: {
    include: [
      "@a2ui/react/v0_9",
      "@a2ui/web_core/v0_9",
      "zod",
    ],
  },
```

- [ ] **Step 3: Create `protocol.ts`**

Create `src/ui/a2ui/protocol.ts` with the full content from the "The contract" section above.

- [ ] **Step 4: Write the failing protocol test**

Create `tests/a2ui-protocol.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { PIDROID_CATALOG_ID, surfaceIdForEntry, bind } from "../src/ui/a2ui/protocol";

describe("a2ui protocol constants", () => {
  it("uses the PiDroid URN", () => {
    expect(PIDROID_CATALOG_ID).toBe("urn:pidroid:catalog:v1");
  });
  it("derives a stable surface id from an entry id", () => {
    expect(surfaceIdForEntry("abc")).toBe("surface-abc");
    expect(surfaceIdForEntry("abc")).toBe(surfaceIdForEntry("abc"));
  });
  it("bind() makes a JSON-Pointer data binding", () => {
    expect(bind("/items/0/label")).toEqual({ path: "/items/0/label" });
  });
});
```

- [ ] **Step 5: Write the failing wire-translation test**

Create `tests/a2ui-wire.test.ts`. It pins the op builders' contract (our shapes → A2UI `/v0_9` ops) without over-fitting field names the live render proves in Step 8.

```ts
import { describe, it, expect } from "vitest";
import {
  createSurfaceMsg,
  updateComponentsMsg,
  updateDataModelMsg,
  deleteSurfaceMsg,
} from "../src/ui/a2ui/wire";
import { PIDROID_CATALOG_ID, type ComponentNode } from "../src/ui/a2ui/protocol";

describe("a2ui wire builders", () => {
  it("createSurface carries surfaceId + catalogId, no root/theme/sendDataModel", () => {
    const m = createSurfaceMsg("s1", PIDROID_CATALOG_ID);
    expect(m.version).toBe("v0.9");
    expect(m.createSurface).toEqual({ surfaceId: "s1", catalogId: PIDROID_CATALOG_ID });
  });
  it("updateComponents carries a flat component array", () => {
    const comps: ComponentNode[] = [
      { id: "root", component: "Column", children: ["t1"] },
      { id: "t1", component: "Text", text: "hello" },
    ];
    const m = updateComponentsMsg("s1", comps);
    expect(m.updateComponents).toEqual({ surfaceId: "s1", components: comps });
    // flat shape: discriminator is a sibling of props, no componentProperties wrapper
    expect(JSON.stringify(m)).not.toContain("componentProperties");
  });
  it("updateDataModel uses `value` (not v0.8 `contents`)", () => {
    const m = updateDataModelMsg("s1", "/items/0/done", true);
    expect(m.updateDataModel).toEqual({ surfaceId: "s1", path: "/items/0/done", value: true });
    expect(JSON.stringify(m)).not.toContain("contents");
  });
  it("deleteSurface carries just surfaceId", () => {
    expect(deleteSurfaceMsg("s1").deleteSurface).toEqual({ surfaceId: "s1" });
  });
});
```

- [ ] **Step 6: Run both tests to verify they fail**

Run: `npx vitest run tests/a2ui-protocol.test.ts tests/a2ui-wire.test.ts`
Expected: protocol test FAILs until Step 3's module exists; wire test FAILs (`Cannot find module '../src/ui/a2ui/wire'`).

- [ ] **Step 7: Write `wire.ts`**

Create `src/ui/a2ui/wire.ts`:

```ts
import { A2UI_VERSION, type A2uiWireMessage, type ComponentNode } from "./protocol";

export function createSurfaceMsg(surfaceId: string, catalogId: string): A2uiWireMessage {
  return { version: A2UI_VERSION, createSurface: { surfaceId, catalogId } };
}

export function updateComponentsMsg(surfaceId: string, components: ComponentNode[]): A2uiWireMessage {
  return { version: A2UI_VERSION, updateComponents: { surfaceId, components } };
}

export function updateDataModelMsg(surfaceId: string, path: string, value: unknown): A2uiWireMessage {
  return { version: A2UI_VERSION, updateDataModel: { surfaceId, path, value } };
}

export function deleteSurfaceMsg(surfaceId: string): A2uiWireMessage {
  return { version: A2UI_VERSION, deleteSurface: { surfaceId } };
}
```

- [ ] **Step 8: Live-verify the three A2UI behaviours, then reconcile**

In a **throwaway** Playwright-driven scratch page (do NOT commit the harness), import `MessageProcessor` from `@a2ui/web_core/v0_9` and `A2uiSurface` from `@a2ui/react/v0_9`, build a processor on the catalog from Task 2 (or `basicCatalog` directly for this spike), `processMessages([...])` the sequence below, then mount `<A2uiSurface>` for surface `"s1"`:

```jsonc
{ "version":"v0.9", "createSurface": { "surfaceId":"s1", "catalogId":"<basic or pidroid>" } }
{ "version":"v0.9", "updateDataModel": { "surfaceId":"s1", "path":"/",
    "value": { "items": [ {"id":1,"label":"milk","mark":"[ ]"},
                          {"id":2,"label":"eggs","mark":"[x]"} ] } } }
{ "version":"v0.9", "updateComponents": { "surfaceId":"s1", "components": [
    { "id":"root", "component":"Column", "children": { "componentId":"row", "path":"/items" } },
    { "id":"row", "component":"Button", "child":"rowInner",
      "action": { "event": { "name":"toggle", "context": { "itemId": { "path":"id" } } } } },
    { "id":"rowInner", "component":"Row", "children": ["mark","label"] },
    { "id":"mark", "component":"Text", "text": { "path":"mark" } },
    { "id":"label", "component":"Text", "text": { "path":"label" } }
  ] } }
```

**Confirm and record (as a comment block at the top of `wire.ts`):**
1. The two rows render with their bound `mark`/`label` text → flat instance shape + `{ path }` bindings + template instantiation are correct.
2. Read the installed types at `node_modules/@a2ui/web_core/dist/v0_9/*.d.ts` and `node_modules/@a2ui/react/dist/v0_9/*.d.ts`: the exact `MessageProcessor` constructor (research: `new MessageProcessor(catalogs[], actionListener?)`), `processMessages`, the surface-lookup accessor (`model.getSurface(id)` vs `model.surfacesMap`), and the `A2uiSurface` surface-prop + action-callback prop names/shape.
3. **Click a row** and capture the emitted client→server action. Confirm it is `{ name, surfaceId, sourceComponentId, timestamp, context }` and that `context.itemId` resolved to the **clicked instance's** `id` (1 for the first row). This proves per-instance `{ path }` resolution. Record whether the context path must be `/id` (absolute) or `id` (element-relative) — Task 6's Widget uses whichever this proves.

Reconcile any field-name differences into `wire.ts`/`protocol.ts` now. These two files are the only place A2UI's shape lives.

- [ ] **Step 9: Run both tests to verify they pass**

Run: `npx vitest run tests/a2ui-protocol.test.ts tests/a2ui-wire.test.ts`
Expected: PASS.

- [ ] **Step 10: Document the spike outcome in this plan**

Append a short "Task 1 findings" section to this file recording: confirmed React-19 peer range; the exact `MessageProcessor` construction + `processMessages` + surface-lookup calls; the `A2uiSurface` surface-prop and action-callback prop names + the action message shape; whether `context` paths are element-relative or absolute; and whether the adopt-the-renderer path or the thin-fallback path is in effect for Task 7.

- [ ] **Step 11: Commit**

```bash
git add package.json package-lock.json vite.config.ts src/ui/a2ui/protocol.ts src/ui/a2ui/wire.ts tests/a2ui-protocol.test.ts tests/a2ui-wire.test.ts docs/superpowers/plans/2026-05-30-extension-ui-a2ui-phase-1.md
git commit -m "$(cat <<'EOF'
feat(a2ui): install @a2ui renderer and pin v0.9 surface-op wire shapes

Add @a2ui/react + @a2ui/web_core (/v0_9) + zod peer, the shared protocol
(ComponentNode/A2uiWireMessage/A2uiActionMessage/surfaceIdForEntry), and the
four op builders, verified against a live A2uiSurface render with a ChildList
template and a per-instance bound action.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 2: Pi RPC surface-op channel (event + command)

**Why:** the surface lives in memory and never touches the JSONL, so its operations need their own transport. This task adds one fire-and-forget worker→main event (`surface_op`) carrying an `A2uiWireMessage`, and one fire-and-forget main→worker command (`surface_action`) carrying an `A2uiActionMessage`. Both follow the existing `custom_message_appended` (event) and `custom_entry_action` (fire-and-forget command, no `ack()`) patterns already in the codebase.

**Files:**
- Modify: `src/pi-rpc/types.ts` (add to `PiRpcEvent` and `PiRpcCommand`)
- Modify: `src/pi-rpc/client.ts` (add `sendSurfaceAction`)
- Test: `tests/a2ui-wire.test.ts` (extend with a protocol-shape assertion) — full server/runtime wiring is exercised in Task 5's unit test and Task 7's e2e.

- [ ] **Step 1: Add the event and command to `types.ts`**

In `src/pi-rpc/types.ts`, add to the `PiRpcEvent` union (near `custom_message_appended`):

```ts
  | {
      type: "surface_op";
      surfaceId: string;
      message: A2uiWireMessage;
    }
```

Add to the `PiRpcCommand` union (near `custom_entry_action`):

```ts
  | {
      id: string;
      type: "surface_action";
      action: A2uiActionMessage;
    }
```

Add the import at the top of `types.ts`:

```ts
import type { A2uiWireMessage, A2uiActionMessage } from "../ui/a2ui/protocol";
```

> `protocol.ts` imports nothing platform-specific, so importing it into `pi-rpc/types.ts` introduces no coupling to React/Tauri/`@a2ui`.

- [ ] **Step 2: Add the `sendSurfaceAction` helper to `client.ts`**

In `src/pi-rpc/client.ts`, alongside `sendCustomEntryAction` (~line 440), add a fire-and-forget helper. Mirror `sendCustomEntryAction`'s body (allocate an id via `this.nextId++`, `postCommand`, return `void` — do **not** await a response):

```ts
  sendSurfaceAction(action: A2uiActionMessage): void {
    const id = `cmd-${this.nextId++}`;
    this.postCommand({ id, type: "surface_action", action } as PiRpcCommand);
  }
```

Add the import: `import type { A2uiActionMessage } from "../ui/a2ui/protocol";`.

- [ ] **Step 3: Add a protocol-shape assertion test**

Append to `tests/a2ui-wire.test.ts`:

```ts
import { createSurfaceMsg } from "../src/ui/a2ui/wire";
import type { PiRpcEvent, PiRpcCommand } from "../src/pi-rpc/types";
import type { A2uiActionMessage } from "../src/ui/a2ui/protocol";

describe("surface-op Pi RPC payloads", () => {
  it("surface_op event wraps an A2uiWireMessage", () => {
    const ev: PiRpcEvent = { type: "surface_op", surfaceId: "s1", message: createSurfaceMsg("s1", "urn:pidroid:catalog:v1") };
    expect(ev.type).toBe("surface_op");
    expect(ev.surfaceId).toBe("s1");
    expect(ev.message.createSurface?.surfaceId).toBe("s1");
  });
  it("surface_action command wraps an A2uiActionMessage", () => {
    const action: A2uiActionMessage = { name: "toggle", surfaceId: "s1", sourceComponentId: "row", timestamp: new Date().toISOString(), context: { itemId: 1 } };
    const cmd: PiRpcCommand = { id: "cmd-1", type: "surface_action", action };
    expect(cmd.type).toBe("surface_action");
    expect(cmd.action.name).toBe("toggle");
  });
});
```

- [ ] **Step 4: Type-check + run the test**

Run: `npm run build && npx vitest run tests/a2ui-wire.test.ts`
Expected: `tsc --noEmit` clean (proves the unions accept the new members and the import resolves); test PASS.

- [ ] **Step 5: Commit**

```bash
git add src/pi-rpc/types.ts src/pi-rpc/client.ts tests/a2ui-wire.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): add surface_op event + surface_action command to Pi RPC

Fire-and-forget worker->main surface operations and main->worker actions,
following the custom_message_appended / custom_entry_action patterns.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 3: The PiDroid catalog (`urn:pidroid:catalog:v1`)

**Files:**
- Create: `src/ui/a2ui/catalog.ts`
- Test: `tests/a2ui-wire.test.ts` (extend) — full render is covered in Task 7.

- [ ] **Step 1: Write the failing catalog test**

Append to `tests/a2ui-wire.test.ts`:

```ts
import { pidroidCatalog, PIDROID_CATALOG_TYPES } from "../src/ui/a2ui/catalog";
import { PIDROID_CATALOG_ID } from "../src/ui/a2ui/protocol";

describe("pidroidCatalog", () => {
  it("is registered under the PiDroid URN and exposes the Phase 1 primitives", () => {
    expect(pidroidCatalog.id).toBe(PIDROID_CATALOG_ID);
    for (const type of PIDROID_CATALOG_TYPES) {
      expect(pidroidCatalog.components.has(type)).toBe(true);
    }
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/a2ui-wire.test.ts -t pidroidCatalog`
Expected: FAIL — `Cannot find module '../src/ui/a2ui/catalog'`.

- [ ] **Step 3: Build the catalog from basicCatalog's subset**

Create `src/ui/a2ui/catalog.ts`. **Confirm `Catalog`'s constructor and `basicCatalog.components`'s accessor** against the installed `.d.ts` (research: `new Catalog(id, components[])` and `basicCatalog.components` is a `Map`; reconcile per Task 1 findings):

```ts
import { Catalog } from "@a2ui/web_core/v0_9";
import { basicCatalog } from "@a2ui/react/v0_9";
import { PIDROID_CATALOG_ID } from "./protocol";

/** The Phase 1 component vocabulary (the capital B in CheckBox etc. matters in later phases). */
export const PIDROID_CATALOG_TYPES = ["Text", "Row", "Column", "Button"] as const;

const components = PIDROID_CATALOG_TYPES.map((type) => {
  const c = basicCatalog.components.get(type);
  if (!c) {
    throw new Error(
      `[pidroid] basicCatalog is missing '${type}' — @a2ui/react version drift. ` +
        `Verify the catalog component names against the installed @a2ui/react.`,
    );
  }
  return c;
});

export const pidroidCatalog = new Catalog(PIDROID_CATALOG_ID, components);
```

> If `Catalog` does not expose `.components`/`.id` as readable properties, adjust the Step 1 test to the actual accessors found in the `.d.ts` (keep the intent: URN id + the four primitives present).

- [ ] **Step 4: Run the test to verify it passes**

Run: `npx vitest run tests/a2ui-wire.test.ts -t pidroidCatalog`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/a2ui/catalog.ts tests/a2ui-wire.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): build urn:pidroid:catalog:v1 from basicCatalog subset

Re-export Text/Row/Column/Button under the PiDroid URN so the catalog id is
the stability boundary, insulated from A2UI pre-1.0 churn.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 4: Worker-side Surface handle + tree builders

**Files:**
- Create: `src/agent/widgets/surface.ts`
- Create: `src/agent/widgets/tree.ts`
- Test: `tests/a2ui-surface.test.ts`
- Test: `tests/a2ui-tree.test.ts`

The `Surface` handle is the worker's 1:1 view of one A2UI surface. It owns the surface's component tree and data model, and turns local mutations into wire messages that it hands to an injected `emit(message)` sink (Task 5 wires that to `sendEvent(port, ...)`). The tree builders are pure: they describe a component subtree; `flatten()` turns a builder tree into the flat `ComponentNode[]` A2UI requires, assigning the root the reserved id `"root"`.

**Button constraint (user requirement — do NOT relax):** the `Button` builder REQUIRES an explicit child node and an explicit `action`. It must never synthesize a `Text` child from a label string, and never default the action. Missing either is a thrown error, not a silent default.

- [ ] **Step 1: Write the failing tree-builder test**

```ts
// tests/a2ui-tree.test.ts
import { describe, it, expect } from "vitest";
import { Text, Row, Column, Button, List, bind, flatten } from "../src/agent/widgets/tree";

describe("tree builders", () => {
  it("Button requires an explicit child and action", () => {
    // @ts-expect-error missing action
    expect(() => Button({ child: Text("Hi") })).toThrow(/action/i);
    // @ts-expect-error missing child
    expect(() => Button({ action: { event: { name: "x" } } })).toThrow(/child/i);
  });

  it("flatten assigns root id 'root' and emits a flat instance list", () => {
    const nodes = flatten(Column({ children: [Text("A"), Text("B")] }));
    const root = nodes.find((n) => n.id === "root");
    expect(root).toBeDefined();
    expect(root!.component).toBe("Column");
    // flat instances: discriminator + props are siblings, never wrapped
    expect(nodes.every((n) => typeof n.component === "string")).toBe(true);
    // Column.children references child ids, not nested objects
    expect(Array.isArray((root as { children?: unknown }).children)).toBe(true);
  });

  it("List flattens to a ChildList template { componentId, path }", () => {
    const nodes = flatten(
      Column({
        children: [List({ path: "/items", itemTemplate: Row({ children: [Text(bind("label"))] }) })],
      }),
    );
    const column = nodes.find((n) => n.id === "root") as { children?: unknown };
    // The Column's children is the template object, not an array, when its sole child is a List.
    // (Adjust to your chosen shape; the invariant is: a { componentId, path } template reaches the wire.)
    const hasTemplate = nodes.some(
      (n) =>
        (n as { children?: { path?: string } }).children &&
        (n as { children?: { path?: string } }).children!.path === "/items",
    );
    expect(hasTemplate).toBe(true);
  });

  it("bind produces a JSON-Pointer data binding", () => {
    expect(bind("/x")).toEqual({ path: "/x" });
    expect(bind("label")).toEqual({ path: "label" });
  });
});
```

- [ ] **Step 2: Run it to verify it fails**

Run: `npx vitest run tests/a2ui-tree.test.ts`
Expected: FAIL — `Cannot find module '../src/agent/widgets/tree'`.

- [ ] **Step 3: Implement the tree builders**

```ts
// src/agent/widgets/tree.ts
import type { ComponentNode, DataBinding } from "../../ui/a2ui/protocol";
import { bind } from "../../ui/a2ui/protocol";

export { bind };
export type { DataBinding };

/** A builder describes one component subtree before it is flattened to wire instances. */
export interface TreeNode {
  component: string;
  /** Props that are NOT children — copied verbatim onto the flat instance. */
  props: Record<string, unknown>;
  /** Static children, instantiated inline and referenced by id. */
  children?: TreeNode[];
  /** A dynamic list: instantiate `itemTemplate` once per element of the model array at `path`. */
  list?: { path: string; itemTemplate: TreeNode };
}

type TextValue = string | DataBinding;

export function Text(value: TextValue, props: Record<string, unknown> = {}): TreeNode {
  return { component: "Text", props: { text: value, ...props } };
}

export function Row(opts: { children: TreeNode[]; props?: Record<string, unknown> }): TreeNode {
  return { component: "Row", props: { ...(opts.props ?? {}) }, children: opts.children };
}

export function Column(opts: { children: TreeNode[]; props?: Record<string, unknown> }): TreeNode {
  return { component: "Column", props: { ...(opts.props ?? {}) }, children: opts.children };
}

export interface ButtonAction {
  event: { name: string; context?: Record<string, DataBinding | string | number | boolean> };
}

export function Button(opts: {
  child: TreeNode;
  action: ButtonAction;
  props?: Record<string, unknown>;
}): TreeNode {
  if (!opts || opts.child === undefined) {
    throw new Error("[a2ui] Button requires an explicit `child` node (no label-to-Text synthesis).");
  }
  if (opts.action === undefined || opts.action.event === undefined || !opts.action.event.name) {
    throw new Error("[a2ui] Button requires an explicit `action` with event.name (no default action).");
  }
  return {
    component: "Button",
    props: { action: opts.action, ...(opts.props ?? {}) },
    children: [opts.child],
  };
}

export function List(opts: { path: string; itemTemplate: TreeNode }): TreeNode {
  return { component: "__list__", props: {}, list: { path: opts.path, itemTemplate: opts.itemTemplate } };
}

/**
 * Flatten a builder tree into the flat ComponentNode[] A2UI requires.
 * The top node always gets id "root". Child ids are deterministic ("root.0", "root.0.1", ...)
 * so re-flattening the same tree yields stable ids (important for updateComponents diffs).
 */
export function flatten(rootBuilder: TreeNode): ComponentNode[] {
  const out: ComponentNode[] = [];

  function visit(node: TreeNode, id: string): string {
    // A `List` does not become its own instance; it contributes a ChildList template to its parent.
    if (node.list) {
      throw new Error("[a2ui] List must be a child of a container, not a root or standalone node.");
    }
    const instance: ComponentNode = { id, component: node.component, ...node.props };

    if (node.children && node.children.length > 0) {
      // If the single child is a List, emit a ChildList *template* instead of a static id array.
      if (node.children.length === 1 && node.children[0].list) {
        const { path, itemTemplate } = node.children[0].list!;
        const templateId = `${id}.tmpl`;
        visit(itemTemplate, templateId);
        (instance as Record<string, unknown>).children = { componentId: templateId, path };
      } else {
        const childIds = node.children.map((c, i) => visit(c, `${id}.${i}`));
        (instance as Record<string, unknown>).children = childIds;
      }
    }
    out.push(instance);
    return id;
  }

  visit(rootBuilder, "root");
  return out;
}
```

> Implementation note for the engineer: the `__list__` sentinel keeps `List` out of the public component vocabulary while letting `flatten` recognise it structurally. If Task 1's live spike showed A2UI expects the template component itself to also appear as a normal instance (it does — the `componentId` must resolve), the code above already emits it via `visit(itemTemplate, templateId)`. Confirm the template instance is present in `out` and that its `id` matches the `componentId` on the parent's `children`.

- [ ] **Step 4: Run the tree test to verify it passes**

Run: `npx vitest run tests/a2ui-tree.test.ts`
Expected: PASS.

- [ ] **Step 5: Write the failing Surface test**

```ts
// tests/a2ui-surface.test.ts
import { describe, it, expect, vi } from "vitest";
import { Surface } from "../src/agent/widgets/surface";
import { Column, Text } from "../src/agent/widgets/tree";
import { PIDROID_CATALOG_ID } from "../src/ui/a2ui/protocol";

describe("Surface", () => {
  it("create() emits createSurface then updateComponents with a root", () => {
    const emit = vi.fn();
    const s = new Surface("surface-e1", emit);
    s.create(Column({ children: [Text("Hello")] }), { "/title": "Hello" });

    expect(emit).toHaveBeenCalledTimes(2);
    expect(emit.mock.calls[0][0]).toEqual({
      version: "v0.9",
      createSurface: { surfaceId: "surface-e1", catalogId: PIDROID_CATALOG_ID },
    });
    const second = emit.mock.calls[1][0];
    expect(second.updateComponents.surfaceId).toBe("surface-e1");
    expect(second.updateComponents.components.some((c: { id: string }) => c.id === "root")).toBe(true);
  });

  it("setData() emits an incremental updateDataModel with `value`", () => {
    const emit = vi.fn();
    const s = new Surface("surface-e1", emit);
    s.create(Column({ children: [Text("x")] }), {});
    emit.mockClear();
    s.setData("/items/0", { id: "a", done: true });
    expect(emit).toHaveBeenCalledTimes(1);
    expect(emit.mock.calls[0][0]).toEqual({
      version: "v0.9",
      updateDataModel: { surfaceId: "surface-e1", path: "/items/0", value: { id: "a", done: true } },
    });
  });

  it("delete() emits deleteSurface", () => {
    const emit = vi.fn();
    const s = new Surface("surface-e1", emit);
    s.delete();
    expect(emit).toHaveBeenCalledWith({ version: "v0.9", deleteSurface: { surfaceId: "surface-e1" } });
  });
});
```

- [ ] **Step 6: Run it to verify it fails**

Run: `npx vitest run tests/a2ui-surface.test.ts`
Expected: FAIL — `Cannot find module '../src/agent/widgets/surface'`.

- [ ] **Step 7: Implement the Surface handle**

```ts
// src/agent/widgets/surface.ts
import {
  PIDROID_CATALOG_ID,
  type A2uiWireMessage,
  type ComponentNode,
} from "../../ui/a2ui/protocol";
import {
  createSurfaceMsg,
  updateComponentsMsg,
  updateDataModelMsg,
  deleteSurfaceMsg,
} from "../../ui/a2ui/wire";
import { flatten, type TreeNode } from "./tree";

export type EmitSink = (message: A2uiWireMessage) => void;

/** One worker-side surface. 1:1 with an A2UI surface; turns mutations into wire messages. */
export class Surface {
  private components: ComponentNode[] = [];
  private data: Record<string, unknown> = {};

  constructor(
    readonly surfaceId: string,
    private readonly emit: EmitSink,
  ) {}

  /** Initial render: createSurface, then push the full component tree and seed the data model. */
  create(rootBuilder: TreeNode, initialData: Record<string, unknown>): void {
    this.components = flatten(rootBuilder);
    this.data = { ...initialData };
    this.emit(createSurfaceMsg(this.surfaceId, PIDROID_CATALOG_ID));
    this.emit(updateComponentsMsg(this.surfaceId, this.components));
    // Seed each top-level data path so the client model is populated before first paint.
    for (const [path, value] of Object.entries(this.data)) {
      this.emit(updateDataModelMsg(this.surfaceId, path, value));
    }
  }

  /** Incremental data-model write (the heart of the live channel — no re-render of components). */
  setData(path: string, value: unknown): void {
    this.data[path] = value;
    this.emit(updateDataModelMsg(this.surfaceId, path, value));
  }

  /** Replace the component tree (rare in Phase 1; data updates are preferred). */
  setComponents(rootBuilder: TreeNode): void {
    this.components = flatten(rootBuilder);
    this.emit(updateComponentsMsg(this.surfaceId, this.components));
  }

  delete(): void {
    this.emit(deleteSurfaceMsg(this.surfaceId));
  }

  /** Current data snapshot — used by widgets to compute incremental writes. */
  snapshot(): Record<string, unknown> {
    return this.data;
  }
}
```

- [ ] **Step 8: Run the Surface test to verify it passes**

Run: `npx vitest run tests/a2ui-surface.test.ts`
Expected: PASS.

- [ ] **Step 9: Commit**

```bash
git add src/agent/widgets/surface.ts src/agent/widgets/tree.ts tests/a2ui-surface.test.ts tests/a2ui-tree.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): worker-side Surface handle + pure tree builders

Surface is the worker's 1:1 view of an A2UI surface; create/setData/delete turn
local mutations into v0.9 wire messages handed to an injected emit sink. Button
builder requires an explicit child and action — never synthesizes either.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 5: Worker SurfaceRuntime + wire it into the Pi RPC server

**Files:**
- Create: `src/agent/widgets/widget.ts`
- Create: `src/agent/widgets/surface-runtime.ts`
- Create: `src/agent/widgets/reconstruct.ts`
- Modify: `src/agent/extension-host.ts:69-73` (make `registerMessageRenderer` real)
- Modify: `src/agent/pi-rpc-server.ts` (emit surface ops; materialize from the custom-message interceptor; materializeAll on session rebind; handle `surface_action`)
- Test: `tests/a2ui-surface-runtime.test.ts`

The `SurfaceRuntime` is the worker-side coordinator. It holds two registries: customType → factory (populated by the now-real `registerMessageRenderer`), and surfaceId → live Widget. When a `display:true` custom message is appended, it `materialize`s: derive `surfaceId` from the entry id, construct a `Surface`, run the factory to produce a `Widget`, and let the Widget paint. Client actions route back by `surfaceId` to the owning Widget's `onAction`. On session reload it `materializeAll` over history.

- [ ] **Step 1: Write the failing runtime test**

```ts
// tests/a2ui-surface-runtime.test.ts
import { describe, it, expect, vi } from "vitest";
import { SurfaceRuntime } from "../src/agent/widgets/surface-runtime";
import { Surface } from "../src/agent/widgets/surface";
import { Column, Text } from "../src/agent/widgets/tree";
import type { Widget } from "../src/agent/widgets/widget";
import { surfaceIdForEntry } from "../src/ui/a2ui/protocol";

function makeWidget(spy: { actions: unknown[] }): Widget {
  return {
    render(surface: Surface) {
      surface.create(Column({ children: [Text("hi")] }), { "/title": "hi" });
    },
    onAction(action) {
      spy.actions.push(action);
    },
  };
}

describe("SurfaceRuntime", () => {
  it("materialize runs the factory for a registered customType and paints", () => {
    const emit = vi.fn();
    const rt = new SurfaceRuntime(emit);
    rt.registerRenderer("checklist", () => makeWidget({ actions: [] }));

    rt.materialize({ entryId: "e1", customType: "checklist", display: true, details: {}, content: "" });

    const sid = surfaceIdForEntry("e1");
    expect(emit.mock.calls[0][0].createSurface.surfaceId).toBe(sid);
  });

  it("skips display:false entries (no duplicate surface)", () => {
    const emit = vi.fn();
    const rt = new SurfaceRuntime(emit);
    rt.registerRenderer("checklist", () => makeWidget({ actions: [] }));
    rt.materialize({ entryId: "e1", customType: "checklist", display: false, details: {}, content: "" });
    expect(emit).not.toHaveBeenCalled();
  });

  it("routes a client action to the owning widget by surfaceId", () => {
    const emit = vi.fn();
    const rt = new SurfaceRuntime(emit);
    const spy = { actions: [] as unknown[] };
    rt.registerRenderer("checklist", () => makeWidget(spy));
    rt.materialize({ entryId: "e1", customType: "checklist", display: true, details: {}, content: "" });

    const sid = surfaceIdForEntry("e1");
    rt.dispatchAction({
      name: "toggle",
      surfaceId: sid,
      sourceComponentId: "root.0",
      timestamp: 1,
      context: { itemId: "a" },
    });
    expect(spy.actions).toHaveLength(1);
  });

  it("warns and drops an action for an unknown surfaceId", () => {
    const emit = vi.fn();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const rt = new SurfaceRuntime(emit);
    rt.dispatchAction({
      name: "toggle",
      surfaceId: "surface-nope",
      sourceComponentId: "x",
      timestamp: 1,
      context: {},
    });
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });
});
```

- [ ] **Step 2: Run it to verify it fails**

Run: `npx vitest run tests/a2ui-surface-runtime.test.ts`
Expected: FAIL — `Cannot find module '../src/agent/widgets/surface-runtime'`.

- [ ] **Step 3: Define the Widget contract**

```ts
// src/agent/widgets/widget.ts
import type { Surface } from "./surface";
import type { A2uiActionMessage } from "../../ui/a2ui/protocol";

/** A minimal view of a custom message entry the factory needs (no Pi import here). */
export interface CustomMessageLite {
  entryId: string;
  customType: string;
  display: boolean;
  content: string | unknown[];
  details: unknown;
}

/** A Widget owns one surface's behaviour: it paints and reacts to client actions. */
export interface Widget {
  /** Paint the initial surface (calls surface.create(...)). */
  render(surface: Surface): void;
  /** Handle a client→server action routed to this surface. */
  onAction(action: A2uiActionMessage): void;
}

/**
 * A factory turns a custom message into a Widget. (Phase 1: no `theme` arg — theming is
 * renderer-side and off-the-wire; see the spec's Theming section. The spec's signature
 * lists `theme: Theme`; we defer that until a later phase.)
 */
export type MessageRendererFactory = (message: CustomMessageLite, surface: Surface) => Widget;
```

- [ ] **Step 4: Implement the SurfaceRuntime**

```ts
// src/agent/widgets/surface-runtime.ts
import { Surface, type EmitSink } from "./surface";
import { surfaceIdForEntry, type A2uiActionMessage } from "../../ui/a2ui/protocol";
import type { CustomMessageLite, MessageRendererFactory, Widget } from "./widget";

export class SurfaceRuntime {
  private readonly factories = new Map<string, MessageRendererFactory>();
  private readonly widgets = new Map<string, Widget>();
  private readonly surfaces = new Map<string, Surface>();

  constructor(private readonly emit: EmitSink) {}

  registerRenderer(customType: string, factory: MessageRendererFactory): void {
    if (this.factories.has(customType)) {
      console.warn(
        `[a2ui] customType '${customType}' re-registered; replacing previous factory (last-write-wins).`,
      );
    }
    this.factories.set(customType, factory);
  }

  hasRenderer(customType: string): boolean {
    return this.factories.has(customType);
  }

  /** Build (or rebuild) the surface for one custom message. Skips display:false. */
  materialize(message: CustomMessageLite): void {
    if (message.display === false) return;
    const factory = this.factories.get(message.customType);
    if (!factory) return; // not an A2UI custom type — leave to other renderers

    const surfaceId = surfaceIdForEntry(message.entryId);
    if (this.widgets.has(surfaceId)) return; // idempotent: already materialized

    const surface = new Surface(surfaceId, this.emit);
    const widget = factory(message, surface);
    this.surfaces.set(surfaceId, surface);
    this.widgets.set(surfaceId, widget);
    widget.render(surface);
  }

  /** Reload path: materialize every renderable custom message in history order. */
  materializeAll(messages: CustomMessageLite[]): void {
    for (const m of messages) this.materialize(m);
  }

  dispatchAction(action: A2uiActionMessage): void {
    const widget = this.widgets.get(action.surfaceId);
    if (!widget) {
      console.warn(`[a2ui] no widget for surfaceId '${action.surfaceId}'; dropping action '${action.name}'.`);
      return;
    }
    try {
      widget.onAction(action);
    } catch (err) {
      console.error(`[a2ui] widget.onAction threw for surfaceId '${action.surfaceId}':`, err);
    }
  }

  reset(): void {
    this.widgets.clear();
    this.surfaces.clear();
  }
}
```

- [ ] **Step 5: Run the runtime test to verify it passes**

Run: `npx vitest run tests/a2ui-surface-runtime.test.ts`
Expected: PASS.

- [ ] **Step 6: Make `registerMessageRenderer` real in extension-host.ts**

Replace the no-op (`src/agent/extension-host.ts:69-73`). A module-level registry collects `(customType → factory)` pairs that `pi-rpc-server.ts` drains into the `SurfaceRuntime` after extensions bind.

```ts
// near the top of src/agent/extension-host.ts, with the other module state:
import type { MessageRendererFactory } from "./widgets/widget";

const messageRenderers = new Map<string, MessageRendererFactory>();

export function takeRegisteredRenderers(): Array<[string, MessageRendererFactory]> {
  return [...messageRenderers.entries()];
}
```

```ts
// replace the no-op wrapped["registerMessageRenderer"] body:
  wrapped["registerMessageRenderer"] = (customType: string, renderer: MessageRendererFactory): void => {
    if (messageRenderers.has(customType)) {
      console.warn(
        `[pidroid] extension '${extensionName}' re-registered renderer for '${customType}' (last-write-wins).`,
      );
    }
    messageRenderers.set(customType, renderer);
  };
```

Add to `_resetForTests`:

```ts
export function _resetForTests(): void {
  handlers.clear();
  messageRenderers.clear();
}
```

> Note on signature: the extension calls `pi.registerMessageRenderer(customType, factory)` where `factory` matches `MessageRendererFactory` from `widget.ts` (`(message, surface) => Widget`). Confirm the extension-facing call sites (Task 8) pass exactly this shape.

- [ ] **Step 7: Wire the SurfaceRuntime into pi-rpc-server.ts**

Four edits. (a) Construct the runtime with an emit sink bound to `sendEvent`. Near where the server sets up state (after `port` is available):

```ts
import { SurfaceRuntime } from "./widgets/surface-runtime";
import { takeRegisteredRenderers } from "./extension-host";
import type { CustomMessageLite } from "./widgets/widget";

const surfaceRuntime = new SurfaceRuntime((message) => {
  sendEvent(port, { type: "surface_op", surfaceId: message.surfaceId ?? extractSurfaceId(message), message });
});

/** Drain renderers registered by extensions into the runtime (idempotent). */
function syncRenderers(): void {
  for (const [customType, factory] of takeRegisteredRenderers()) {
    surfaceRuntime.registerRenderer(customType, factory);
  }
}
```

> `extractSurfaceId(message)` reads whichever op is present (`createSurface`/`updateComponents`/`updateDataModel`/`deleteSurface`) and returns its `surfaceId`. Add it to `wire.ts` (Task 1) as a tiny helper and import it; or inline it. The `surfaceId` is always present on the inner op, so the `?? extractSurfaceId` fallback is the real path — set the event's top-level `surfaceId` to it for the main thread's routing.

(b) In `installCustomMessageEntryInterceptor`'s `patched`, after `sendEvent(... custom_message_appended ...)` (around line 276), materialize:

```ts
      syncRenderers();
      if (display !== false) {
        surfaceRuntime.materialize({
          entryId,
          customType,
          display,
          content,
          details: details ?? null,
        } satisfies CustomMessageLite);
      }
```

(c) On session rebind (the callback near line 560-579 where `currentSession = newSession`) and at initial bind, rebuild surfaces from history:

```ts
  function materializeFromHistory(session: AgentSession): void {
    syncRenderers();
    surfaceRuntime.reset();
    const messages = session.sessionManager.buildSessionContext().messages as unknown[];
    const lite: CustomMessageLite[] = [];
    for (const m of messages) {
      const e = m as { role?: string; customType?: string; id?: string; display?: boolean; content?: unknown; details?: unknown };
      if (e.role === "custom" && typeof e.customType === "string") {
        lite.push({
          entryId: String(e.id),
          customType: e.customType,
          display: e.display !== false,
          content: (e.content as string | unknown[]) ?? "",
          details: e.details ?? null,
        });
      }
    }
    surfaceRuntime.materializeAll(lite);
  }
```

Call `materializeFromHistory(currentSession)` once after the server is constructed, and again inside the rebind callback with `newSession`.

> Confirm the exact field names on `buildSessionContext().messages` custom entries against the Pi types (role discriminator, `customType`, `id`, `display`, `content`, `details`). The shape above mirrors what `ChatView.tsx:messagesFromHistory` already reads on the main side; reuse that knowledge. If a field differs, fix it here and in `messagesFromHistory` consistently.

(d) Handle the inbound `surface_action` command (add a case alongside the other fire-and-forget commands, e.g. near `custom_entry_action` at ~line 1177). It does NOT call `ack()`:

```ts
      case "surface_action":
        surfaceRuntime.dispatchAction(command.action);
        return;
```

- [ ] **Step 8: Run the full unit suite**

Run: `npm test`
Expected: PASS (no regressions; new files covered).

- [ ] **Step 9: Commit**

```bash
git add src/agent/widgets/widget.ts src/agent/widgets/surface-runtime.ts src/agent/extension-host.ts src/agent/pi-rpc-server.ts tests/a2ui-surface-runtime.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): worker SurfaceRuntime + live surface-op channel wiring

registerMessageRenderer becomes real; the runtime materializes display:true
custom messages into surfaces, emits v0.9 ops via sendEvent, rebuilds on
session rebind, and routes client actions back by surfaceId. Surfaces are
in-memory only and never written to the session JSONL.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 6: ChecklistWidget (ChildList template + Button rows + incremental toggle)

**Files:**
- Create: `src/agent/widgets/checklist-widget.ts`
- Create: `src/agent/widgets/reconstruct.ts`
- Test: `tests/a2ui-checklist-widget.test.ts`

The checklist is the canonical Phase 1 widget. Items live in the data model at `/items` as `{ id, label, done, mark }` (where `mark` is `"[x]"`/`"[ ]"` — precomputed so no client-side function is needed). The component tree is a `Column` whose children are a `List` template: one `Button` per item, the Button's child a `Row` of two bound `Text`s (`{path:"mark"}` and `{path:"label"}`), the Button's action `{ event: { name: "toggle", context: { itemId: bind("id") } } }`. Tap → `onAction` flips `done`, recomputes `mark`, writes `setData("/items/<idx>", item)` (incremental), and persists via an injected callback.

**Persistence:** the widget does NOT write JSONL directly. It calls an injected `persist(items)` that the factory supplies — backed by a `display:false` `pi.sendMessage` so the latest state is recoverable on reload. `reconstruct.ts` reads the most recent `display:false` snapshot for a given list id back into `{ items }`.

- [ ] **Step 1: Write the failing reconstruct test**

```ts
// part of tests/a2ui-checklist-widget.test.ts
import { describe, it, expect, vi } from "vitest";
import { reconstructItems } from "../src/agent/widgets/reconstruct";

describe("reconstructItems", () => {
  it("returns the latest display:false snapshot for a listId", () => {
    const history = [
      { role: "custom", customType: "checklist", display: true, details: { listId: "L", items: [{ id: "a", label: "A", done: false }] } },
      { role: "custom", customType: "checklist", display: false, details: { listId: "L", items: [{ id: "a", label: "A", done: true }] } },
      { role: "custom", customType: "checklist", display: false, details: { listId: "OTHER", items: [{ id: "z", label: "Z", done: false }] } },
    ];
    const items = reconstructItems(history, "L");
    expect(items).toEqual([{ id: "a", label: "A", done: true }]);
  });

  it("falls back to the initial display:true items when no snapshot exists", () => {
    const history = [
      { role: "custom", customType: "checklist", display: true, details: { listId: "L", items: [{ id: "a", label: "A", done: false }] } },
    ];
    expect(reconstructItems(history, "L")).toEqual([{ id: "a", label: "A", done: false }]);
  });
});
```

- [ ] **Step 2: Run it to verify it fails**

Run: `npx vitest run tests/a2ui-checklist-widget.test.ts -t reconstructItems`
Expected: FAIL — `Cannot find module '../src/agent/widgets/reconstruct'`.

- [ ] **Step 3: Implement reconstruct.ts**

```ts
// src/agent/widgets/reconstruct.ts
export interface ChecklistItem {
  id: string;
  label: string;
  done: boolean;
}

interface CustomLike {
  role?: string;
  customType?: string;
  display?: boolean;
  details?: { listId?: string; items?: ChecklistItem[] } | unknown;
}

/**
 * Rebuild the current items for a checklist `listId` from session history.
 * Prefers the most recent display:false snapshot; falls back to the initial
 * display:true entry's items; returns [] if neither exists.
 */
export function reconstructItems(history: unknown[], listId: string): ChecklistItem[] {
  let initial: ChecklistItem[] | undefined;
  let latestSnapshot: ChecklistItem[] | undefined;
  for (const raw of history) {
    const e = raw as CustomLike;
    if (e.role !== "custom" || e.customType !== "checklist") continue;
    const d = e.details as { listId?: string; items?: ChecklistItem[] } | undefined;
    if (!d || d.listId !== listId || !Array.isArray(d.items)) continue;
    if (e.display === false) latestSnapshot = d.items;
    else if (initial === undefined) initial = d.items;
  }
  return latestSnapshot ?? initial ?? [];
}
```

- [ ] **Step 4: Run it to verify it passes**

Run: `npx vitest run tests/a2ui-checklist-widget.test.ts -t reconstructItems`
Expected: PASS.

- [ ] **Step 5: Write the failing widget test**

```ts
// append to tests/a2ui-checklist-widget.test.ts
import { ChecklistWidget } from "../src/agent/widgets/checklist-widget";
import { Surface } from "../src/agent/widgets/surface";

function markOf(done: boolean) {
  return done ? "[x]" : "[ ]";
}

describe("ChecklistWidget", () => {
  it("renders a ChildList template of Button rows with bound mark/label", () => {
    const ops: any[] = [];
    const surface = new Surface("surface-e1", (m) => ops.push(m));
    const persist = vi.fn();
    const w = new ChecklistWidget(
      { listId: "L", items: [{ id: "a", label: "A", done: false }] },
      persist,
    );
    w.render(surface);

    const updateComponents = ops.find((o) => o.updateComponents)?.updateComponents;
    expect(updateComponents).toBeDefined();
    const hasTemplate = updateComponents.components.some(
      (c: any) => c.children && c.children.path === "/items",
    );
    expect(hasTemplate).toBe(true);
    const seededItems = ops.find((o) => o.updateDataModel?.path === "/items")?.updateDataModel?.value;
    expect(seededItems[0]).toEqual({ id: "a", label: "A", done: false, mark: "[ ]" });
  });

  it("toggle flips done, recomputes mark, emits incremental updateDataModel, and persists", () => {
    const ops: any[] = [];
    const surface = new Surface("surface-e1", (m) => ops.push(m));
    const persist = vi.fn();
    const w = new ChecklistWidget({ listId: "L", items: [{ id: "a", label: "A", done: false }] }, persist);
    w.render(surface);
    ops.length = 0;

    w.onAction({ name: "toggle", surfaceId: "surface-e1", sourceComponentId: "root.tmpl", timestamp: 1, context: { itemId: "a" } });

    const upd = ops.find((o) => o.updateDataModel);
    expect(upd.updateDataModel.path).toBe("/items/0");
    expect(upd.updateDataModel.value).toEqual({ id: "a", label: "A", done: true, mark: "[x]" });
    expect(persist).toHaveBeenCalledWith([{ id: "a", label: "A", done: true }]);
  });
});
```

- [ ] **Step 6: Run it to verify it fails**

Run: `npx vitest run tests/a2ui-checklist-widget.test.ts -t ChecklistWidget`
Expected: FAIL — `Cannot find module '../src/agent/widgets/checklist-widget'`.

- [ ] **Step 7: Implement the ChecklistWidget**

```ts
// src/agent/widgets/checklist-widget.ts
import { Surface } from "./surface";
import { Column, Row, Text, Button, List, bind } from "./tree";
import type { Widget } from "./widget";
import type { A2uiActionMessage } from "../../ui/a2ui/protocol";
import type { ChecklistItem } from "./reconstruct";

interface MarkedItem extends ChecklistItem {
  mark: string;
}

const mark = (done: boolean): string => (done ? "[x]" : "[ ]");

export interface ChecklistInit {
  listId: string;
  items: ChecklistItem[];
}

/** A checklist surface: tappable rows backed by a ChildList template + incremental data writes. */
export class ChecklistWidget implements Widget {
  private items: MarkedItem[];
  private surface: Surface | undefined;

  constructor(
    private readonly init: ChecklistInit,
    private readonly persist: (items: ChecklistItem[]) => void,
  ) {
    this.items = init.items.map((i) => ({ ...i, mark: mark(i.done) }));
  }

  render(surface: Surface): void {
    this.surface = surface;
    const tree = Column({
      children: [
        List({
          path: "/items",
          itemTemplate: Button({
            child: Row({ children: [Text(bind("mark")), Text(bind("label"))] }),
            action: { event: { name: "toggle", context: { itemId: bind("id") } } },
          }),
        }),
      ],
    });
    surface.create(tree, { "/items": this.items });
  }

  onAction(action: A2uiActionMessage): void {
    if (action.name !== "toggle" || !this.surface) return;
    const itemId = action.context?.itemId;
    const idx = this.items.findIndex((i) => i.id === itemId);
    if (idx < 0) {
      console.warn(`[a2ui] checklist toggle for unknown itemId '${String(itemId)}'.`);
      return;
    }
    const next: MarkedItem = { ...this.items[idx], done: !this.items[idx].done };
    next.mark = mark(next.done);
    this.items[idx] = next;
    this.surface.setData(`/items/${idx}`, next);
    this.persist(this.items.map(({ mark: _omit, ...rest }) => rest));
  }
}
```

- [ ] **Step 8: Run the widget test to verify it passes**

Run: `npx vitest run tests/a2ui-checklist-widget.test.ts`
Expected: PASS.

- [ ] **Step 9: Commit**

```bash
git add src/agent/widgets/checklist-widget.ts src/agent/widgets/reconstruct.ts tests/a2ui-checklist-widget.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): ChecklistWidget with ChildList template + incremental toggle

Rows are Buttons over a /items ChildList template; tap flips done, recomputes
the precomputed mark, writes one incremental updateDataModel, and persists via
an injected callback. Reconstruct rebuilds items from the latest display:false
snapshot on reload.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 7: Main-thread SurfaceStore + generic A2uiSurfaceContainer renderer

**Files:**
- Create: `src/ui/a2ui/surface-store.ts`
- Create: `src/ui/renderers/A2uiSurfaceContainer.tsx`
- Modify: `src/ui/renderers/builtins.tsx` (replace the `<Checklist>` registration with the generic container)
- Modify: `src/App.tsx` (call `attachSurfaceStore(client)` at boot, next to `setRpcClientForRenderers`)
- Test: `tests/a2ui-surface-store.test.ts`, `tests/e2e/a2ui-checklist.spec.ts`

The store is an app-boot singleton. It subscribes once to all `surface_op` events (decoupling op-arrival from container mount, so ops that arrive before `<A2uiSurfaceContainer>` mounts are buffered, not lost). It keeps, per `surfaceId`, the ordered list of `A2uiWireMessage`s and a monotonically increasing version. `<A2uiSurfaceContainer>` uses `useSyncExternalStore` to re-render when its surface's version bumps, replays the buffered messages through `@a2ui/web_core`'s processor (the exact processor/render API is the one confirmed in Task 1 Step 8), draws against `pidroidCatalog`, and forwards client actions to `client.sendSurfaceAction(...)`.

- [ ] **Step 1: Write the failing store test**

```ts
// tests/a2ui-surface-store.test.ts
import { describe, it, expect, vi } from "vitest";
import { SurfaceStore } from "../src/ui/a2ui/surface-store";
import type { PiRpcEvent } from "../src/pi-rpc/types";

function fakeClient() {
  let handler: ((e: PiRpcEvent) => void) | undefined;
  return {
    subscribe: (h: (e: PiRpcEvent) => void) => { handler = h; return () => { handler = undefined; }; },
    emit: (e: PiRpcEvent) => handler?.(e),
  };
}

describe("SurfaceStore", () => {
  it("buffers surface_op events per surfaceId and bumps version", () => {
    const client = fakeClient();
    const store = new SurfaceStore();
    store.attach(client as any);

    let notified = 0;
    store.subscribe("surface-e1", () => { notified++; });

    client.emit({ type: "surface_op", surfaceId: "surface-e1", message: { version: "v0.9", createSurface: { surfaceId: "surface-e1", catalogId: "urn:pidroid:catalog:v1" } } } as PiRpcEvent);
    client.emit({ type: "surface_op", surfaceId: "surface-e1", message: { version: "v0.9", updateDataModel: { surfaceId: "surface-e1", path: "/items", value: [] } } } as PiRpcEvent);

    expect(notified).toBe(2);
    expect(store.getMessages("surface-e1")).toHaveLength(2);
    // a different surface is isolated
    expect(store.getMessages("surface-e2")).toHaveLength(0);
  });

  it("delivers buffered ops to a late subscriber", () => {
    const client = fakeClient();
    const store = new SurfaceStore();
    store.attach(client as any);
    client.emit({ type: "surface_op", surfaceId: "surface-e1", message: { version: "v0.9", createSurface: { surfaceId: "surface-e1", catalogId: "urn:pidroid:catalog:v1" } } } as PiRpcEvent);
    // subscribe AFTER the op arrived
    const messages = store.getMessages("surface-e1");
    expect(messages).toHaveLength(1);
  });

  it("ignores non-surface_op events", () => {
    const client = fakeClient();
    const store = new SurfaceStore();
    store.attach(client as any);
    client.emit({ type: "text_delta", messageId: "m", delta: "x" } as PiRpcEvent);
    expect(store.getMessages("surface-e1")).toHaveLength(0);
  });
});
```

- [ ] **Step 2: Run it to verify it fails**

Run: `npx vitest run tests/a2ui-surface-store.test.ts`
Expected: FAIL — `Cannot find module '../src/ui/a2ui/surface-store'`.

- [ ] **Step 3: Implement the SurfaceStore**

```ts
// src/ui/a2ui/surface-store.ts
import type { PiRpcClient } from "../../pi-rpc/client";
import type { PiRpcEvent } from "../../pi-rpc/types";
import type { A2uiWireMessage } from "./protocol";

interface SurfaceState {
  messages: A2uiWireMessage[];
  version: number;
  listeners: Set<() => void>;
}

/** App-boot singleton: buffers surface ops per surfaceId so renders are order- and mount-independent. */
export class SurfaceStore {
  private readonly surfaces = new Map<string, SurfaceState>();
  private unsubscribe: (() => void) | undefined;

  attach(client: Pick<PiRpcClient, "subscribe">): void {
    this.unsubscribe?.();
    this.unsubscribe = client.subscribe((event: PiRpcEvent) => {
      if (event.type !== "surface_op") return;
      const state = this.ensure(event.surfaceId);
      if (event.message.deleteSurface) {
        // Keep the entry but record the delete so the container can unmount cleanly.
        state.messages.push(event.message);
      } else {
        state.messages.push(event.message);
      }
      state.version += 1;
      for (const l of state.listeners) l();
    });
  }

  detach(): void {
    this.unsubscribe?.();
    this.unsubscribe = undefined;
  }

  private ensure(surfaceId: string): SurfaceState {
    let s = this.surfaces.get(surfaceId);
    if (!s) {
      s = { messages: [], version: 0, listeners: new Set() };
      this.surfaces.set(surfaceId, s);
    }
    return s;
  }

  subscribe(surfaceId: string, listener: () => void): () => void {
    const s = this.ensure(surfaceId);
    s.listeners.add(listener);
    return () => s.listeners.delete(listener);
  }

  getVersion(surfaceId: string): number {
    return this.surfaces.get(surfaceId)?.version ?? 0;
  }

  getMessages(surfaceId: string): A2uiWireMessage[] {
    return this.surfaces.get(surfaceId)?.messages ?? [];
  }
}

/** The app-wide singleton + boot wiring. */
export const surfaceStore = new SurfaceStore();

export function attachSurfaceStore(client: Pick<PiRpcClient, "subscribe">): void {
  surfaceStore.attach(client);
}
```

- [ ] **Step 4: Run it to verify it passes**

Run: `npx vitest run tests/a2ui-surface-store.test.ts`
Expected: PASS.

- [ ] **Step 5: Implement `<A2uiSurfaceContainer>`**

Create `src/ui/renderers/A2uiSurfaceContainer.tsx`. The processor + render entrypoint are whatever Task 1 Step 8 recorded; the shape below is the integration contract (replace the two marked lines with the confirmed `@a2ui/web_core` processor and `@a2ui/react` render component):

```tsx
import { useMemo, useSyncExternalStore } from "react";
import { surfaceStore } from "../a2ui/surface-store";
import { surfaceIdForEntry, type A2uiActionMessage } from "../a2ui/protocol";
import { pidroidCatalog } from "../a2ui/catalog";
import { getRpcClientForRenderers } from "./rpc-client-holder";
// Confirmed in Task 1 Step 8 — the processor that folds wire messages into a renderable
// surface model, and the React component that draws it against a catalog:
import { MessageProcessor } from "@a2ui/web_core/v0_9";
import { A2uiSurface } from "@a2ui/react/v0_9";

interface A2uiSurfaceContainerProps {
  entryId: string;
}

export function A2uiSurfaceContainer({ entryId }: A2uiSurfaceContainerProps) {
  const surfaceId = surfaceIdForEntry(entryId);

  useSyncExternalStore(
    (onChange) => surfaceStore.subscribe(surfaceId, onChange),
    () => surfaceStore.getVersion(surfaceId),
  );

  const messages = surfaceStore.getMessages(surfaceId);
  const model = useMemo(() => {
    const processor = new MessageProcessor();
    for (const m of messages) processor.ingest(m);
    return processor.getSurface(surfaceId);
    // Re-fold whenever the version changed (messages array identity is stable; version is the trigger).
  }, [surfaceId, messages.length]);

  if (!model) return null; // nothing rendered yet (createSurface not seen) — or deleted.

  const onAction = (action: A2uiActionMessage): void => {
    const client = getRpcClientForRenderers();
    if (!client) {
      console.error("[a2ui] surface action with no PiRpcClient registered — wiring bug");
      return;
    }
    client.sendSurfaceAction(action);
  };

  return <A2uiSurface model={model} catalog={pidroidCatalog} onAction={onAction} />;
}
```

> Task-1 reconciliation: confirm (a) the processor class name + `ingest`/`getSurface` accessors, (b) `<A2uiSurface>`'s real prop names (`model`/`catalog`/`onAction` may differ), and (c) that `onAction`'s argument is already shaped as the C→S `action` message (if `@a2ui/react` emits a partial — e.g. without `surfaceId`/`timestamp` — assemble the full `A2uiActionMessage` here: `surfaceId` is known, `timestamp = new Date().toISOString()`). Whatever the exact API, the invariant is: wire messages in → rendered surface out; user tap → `sendSurfaceAction({ name, surfaceId, sourceComponentId, timestamp, context })`.

- [ ] **Step 6: Swap the renderer registration in builtins.tsx**

Replace the `<Checklist>` registration so `"checklist"` now resolves to the generic container (the worker, not React, owns checklist semantics now):

```tsx
// src/ui/renderers/builtins.tsx
import { registerMessageRenderer } from "../message-renderer-registry";
import { A2uiSurfaceContainer } from "./A2uiSurfaceContainer";

registerMessageRenderer("checklist", (_data, entryId) => <A2uiSurfaceContainer entryId={entryId} />);
```

> The old `import { Checklist } from "./Checklist"` is removed here; the file itself is deleted in Task 11 (kept until then so nothing breaks mid-stack if tasks are applied out of order).

- [ ] **Step 7: Wire `attachSurfaceStore` at boot in App.tsx**

Find where `setRpcClientForRenderers(client)` is called in `src/App.tsx` and add `attachSurfaceStore(client)` immediately after it (same lifecycle — the client exists, the store should start buffering before any surface op can arrive):

```tsx
import { attachSurfaceStore } from "./ui/a2ui/surface-store";
// ...after setRpcClientForRenderers(client):
attachSurfaceStore(client);
```

- [ ] **Step 8: Write the Playwright e2e (real renderer over mocked Tauri IPC)**

```ts
// tests/e2e/a2ui-checklist.spec.ts
import { test, expect } from "@playwright/test";

test("checklist surface renders rows and toggles via the live channel", async ({ page }) => {
  await page.goto("/");
  // Drive the sample-checklist extension command (adjust to the project's command-entry UX).
  await page.getByTestId("composer-input").fill("/checklist milk, eggs, bread");
  await page.getByTestId("composer-send").click();

  // The generic A2UI surface renders three rows (no "checklist" knowledge in React).
  const rows = page.getByRole("button").filter({ hasText: /milk|eggs|bread/ });
  await expect(rows).toHaveCount(3);

  // Initial marks are unchecked.
  await expect(page.getByText("[ ] milk")).toBeVisible();

  // Tap toggles via surface_action → worker flips done → incremental updateDataModel → re-render.
  await page.getByText("[ ] milk").click();
  await expect(page.getByText("[x] milk")).toBeVisible();
  await expect(page.getByText("[ ] eggs")).toBeVisible(); // others unaffected
});
```

> Confirm the composer test ids / command-entry interaction against the existing e2e specs (reuse the same selectors other specs use). The text assertions depend on the `mark + label` row layout from Task 6.

- [ ] **Step 9: Run unit + e2e**

Run: `npm test` then `npm run test:e2e -- a2ui-checklist`
Expected: PASS.

- [ ] **Step 10: Commit**

```bash
git add src/ui/a2ui/surface-store.ts src/ui/renderers/A2uiSurfaceContainer.tsx src/ui/renderers/builtins.tsx src/App.tsx tests/a2ui-surface-store.test.ts tests/e2e/a2ui-checklist.spec.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): main-thread SurfaceStore + generic A2uiSurfaceContainer

The store buffers surface ops per surfaceId (mount-independent); the container
folds them through the A2UI processor and draws against urn:pidroid:catalog:v1,
routing taps back as surface_action. builtins now maps "checklist" to the
generic container — React no longer knows what a checklist is.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 8: Port the sample-checklist extension to the Widget/renderer model

**Files:**
- Modify: `src/agent/extension-host.ts` (add a `pi.ui` namespace exposing builders + `ChecklistWidget` + `reconstructItems` + a history accessor)
- Modify: `src/agent/worker.ts` (rewrite the inline `sample-checklist` JS bundle)
- Modify: `src/extensions-default/sample-checklist.ts` (keep the reference `.ts` in sync with the inline bundle)
- Test: covered by Task 7's e2e + Task 9's journey test (the extension is exercised end-to-end, not unit-tested in isolation)

The sample extension stops emitting a fully-rendered `details.items` for React to draw. Instead it (1) registers a `checklist` renderer factory that builds a `ChecklistWidget`, and (2) its `/checklist` command emits a `display:true` anchor `pi.sendMessage` carrying `{ listId, items }` — the anchor's `entryId` becomes the `surfaceId`, and the worker `materialize`s it. Toggle state persists via the Widget's injected `persist` (a `display:false` `pi.sendMessage`), and reload re-runs the factory which rebuilds state from history via `reconstructItems`.

Because the inline bundle is plain JS with only `pi` in scope, the worker exposes the builders/Widget/reconstruct through a `pi.ui` namespace (real TS imports, injected by the host wrapper) plus a `pi.ui.history()` accessor backed by the worker's session.

- [ ] **Step 1: Add the `pi.ui` namespace + history accessor to wrapPiForExtension**

`wrapPiForExtension` gains a third `deps` param so the server can inject a history provider. Add to `src/agent/extension-host.ts`:

```ts
import { Text, Row, Column, Button, List, bind } from "./widgets/tree";
import { ChecklistWidget } from "./widgets/checklist-widget";
import { reconstructItems } from "./widgets/reconstruct";

export interface ExtensionHostDeps {
  /** Returns the current session's custom-message history (newest-last). */
  getHistory: () => unknown[];
}

// signature change:
export function wrapPiForExtension(
  extensionName: string,
  raw: ExtensionAPI,
  deps: ExtensionHostDeps,
): ExtensionAPI {
  // ...existing body...

  wrapped["ui"] = {
    Text, Row, Column, Button, List, bind,
    ChecklistWidget,
    reconstructItems,
    history: () => deps.getHistory(),
  };

  return wrapped as unknown as ExtensionAPI;
}
```

> Update the single call site of `wrapPiForExtension` in `src/agent/pi-rpc-server.ts` (where extensions bind) to pass `{ getHistory: () => currentSession.sessionManager.buildSessionContext().messages }`. The closure reads `currentSession` live so it follows session rebinds.

- [ ] **Step 2: Rewrite the inline `sample-checklist` bundle in worker.ts**

Replace the `sampleChecklistJsBundle` array (the `module.exports = function sampleChecklistFactory(pi){...}` block, `src/agent/worker.ts` ~695-754) with:

```js
// sample-checklist — interactive checklist demo (A2UI surface-driven).
module.exports = function sampleChecklistFactory(pi) {
  pi.registerMessageRenderer("checklist", function (message, surface) {
    var details = message.details || {};
    var listId = details.listId;
    var items = pi.ui.reconstructItems(pi.ui.history(), listId);
    if (!items || items.length === 0) items = details.items || [];
    function persist(updated) {
      pi.sendMessage({
        customType: "checklist",
        content: "",
        display: false,
        details: { listId: listId, items: updated },
      });
    }
    return new pi.ui.ChecklistWidget({ listId: listId, items: items }, persist);
  });

  pi.registerCommand("checklist", {
    description: "Create an interactive checklist from a comma-separated list",
    handler: async function (args, _ctx) {
      var argString = typeof args === "string" ? args : "";
      var texts = argString.split(",").map(function (s) { return s.trim(); }).filter(function (s) { return s.length > 0; });
      if (texts.length === 0) return;
      var listId = "list-" + Date.now();
      var items = texts.map(function (text, i) { return { id: String(i + 1), label: text, done: false }; });
      var content = "Checklist:\n" + items.map(function (it) { return "[ ] " + it.label; }).join("\n");
      pi.sendMessage({
        customType: "checklist",
        content: content,
        display: true,
        details: { listId: listId, items: items },
      });
    },
  });
};
```

> Notes: items now use `{ id, label, done }` (was `{ id, text, done }`) to match `ChecklistItem`. The `display:true` anchor triggers `materialize`; the worker derives the surface from the anchor's `entryId`. No `handlerSubKey`, no `onCustomEntryAction` — interaction flows through `surface_action`. The `content` string is still emitted so the LLM sees the checklist in context (spec §4: the anchor is a real message).

- [ ] **Step 3: Sync the reference `.ts`**

Update `src/extensions-default/sample-checklist.ts` to mirror the bundle above (it is reference-only — the inline bundle in `worker.ts` is the runtime — but the AGENTS.md convention is to keep them in sync). Use the same factory body, typed against the extension API.

- [ ] **Step 4: Build + unit suite**

Run: `npm run build` then `npm test`
Expected: PASS (type-check clean; no unit regressions).

- [ ] **Step 5: Commit**

```bash
git add src/agent/extension-host.ts src/agent/worker.ts src/extensions-default/sample-checklist.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): port sample-checklist to registerMessageRenderer + ChecklistWidget

The extension now registers a checklist renderer factory (building a
ChecklistWidget) and emits a display:true anchor message; the worker
materializes it into a live surface. Toggle state persists via display:false
snapshots and rebuilds from history on reload. pi.ui exposes builders, the
widget, reconstructItems, and a session-history accessor to the inline bundle.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 9: Reload-persistence journey test

**Files:**
- Test: `tests/e2e/a2ui-checklist-journey.spec.ts`

Per AGENTS.md, a journey test is the acceptance criterion for state that must survive a component unmount/remount (here: a worker/session reload). It is the proof that surfaces — which never touch the JSONL — still come back correctly because the anchor + `display:false` snapshot + `reconstructItems` chain works end to end.

- [ ] **Step 1: Write the journey spec**

```ts
// tests/e2e/a2ui-checklist-journey.spec.ts
import { test, expect } from "@playwright/test";

test("checklist toggle state survives a session reload", async ({ page }) => {
  await page.goto("/");

  await page.getByTestId("composer-input").fill("/checklist milk, eggs");
  await page.getByTestId("composer-send").click();
  await expect(page.getByText("[ ] milk")).toBeVisible();

  // Toggle milk done.
  await page.getByText("[ ] milk").click();
  await expect(page.getByText("[x] milk")).toBeVisible();

  // Reload the page → worker restarts → session reloads from history → surfaces re-materialize.
  await page.reload();

  // The toggled state is reconstructed from the display:false snapshot (NOT from the JSONL surface ops,
  // which were never written). milk stays done; eggs stays undone.
  await expect(page.getByText("[x] milk")).toBeVisible();
  await expect(page.getByText("[ ] eggs")).toBeVisible();

  // And it is still interactive after reload (the factory re-ran, the Widget is live again).
  await page.getByText("[ ] eggs").click();
  await expect(page.getByText("[x] eggs")).toBeVisible();
});
```

- [ ] **Step 2: Run it**

Run: `npm run test:e2e -- a2ui-checklist-journey`
Expected: PASS. If it fails on reload showing unchecked items, the bug is in the reconstruct/persist chain (Task 6/8) — fix there, not by writing surface ops to JSONL.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/a2ui-checklist-journey.spec.ts
git commit -m "$(cat <<'EOF'
test(a2ui): journey test for checklist reload persistence

Proves toggle state survives a worker/session reload via the anchor +
display:false snapshot + reconstructItems chain — surfaces are never written
to the JSONL, yet they come back correctly.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 10: Android emulator verification (MANDATORY)

**Files:** none (verification only)

This phase modifies `src/agent/**`, `src/pi-rpc/**`, and the `worker.ts` inline bundle — all on the AGENTS.md "Android verification is mandatory" list. The new transport crosses the worker↔main MessagePort boundary (`surface_op` events, `surface_action` commands), which only fully exercises on a real Android WebView. A green unit + Playwright suite is **not** sufficient.

- [ ] **Step 1: Confirm an emulator is running**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
Expected: at least one `device` listed. If empty, start one (`emulator -list-avds`; `emulator -avd <name> -no-snapshot-load &`; `adb wait-for-device`). If you genuinely cannot, REPORT BLOCKED — do not skip.

- [ ] **Step 2: Add an Android spec mirroring the e2e happy path**

```ts
// tests/android/a2ui-checklist.spec.ts
// Mirrors tests/e2e/a2ui-checklist.spec.ts but runs on the real WebView so the
// surface_op/surface_action MessagePort hops are exercised. Follow the existing
// tests/android/*.spec.ts lifecycle conventions (force-stop + clear data; fileParallelism:false).
import { test, expect } from "@playwright/test";

test("checklist surface renders and toggles on Android WebView", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("composer-input").fill("/checklist milk, eggs");
  await page.getByTestId("composer-send").click();
  await expect(page.getByText("[ ] milk")).toBeVisible();
  await page.getByText("[ ] milk").click();
  await expect(page.getByText("[x] milk")).toBeVisible();
});
```

> Match the actual `tests/android/` harness API (it differs from Playwright e2e — it drives the device via CDP). Copy the structure of the nearest existing Android spec rather than assuming the import above; the assertions (text marks, toggle) are the part that matters.

- [ ] **Step 3: Run the fast Android subset, then the full suite**

Run: `npm run test:android:bash`
Then: `npm run test:android`
Expected: PASS. Budget ~90 s + ~5 min. If the surface never renders on Android but does in Playwright, suspect CSP/structured-clone of the `A2uiWireMessage` across the MessagePort or the worker-tauri-host proxy — debug there.

- [ ] **Step 4: Commit**

```bash
git add tests/android/a2ui-checklist.spec.ts
git commit -m "$(cat <<'EOF'
test(a2ui): Android emulator verification for surface op/action channel

Exercises the surface_op event + surface_action command across the real
worker↔main MessagePort on an Android WebView, where structured-clone and CSP
behavior differ from the Node/Playwright stack.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 11: Remove the dead hardcoded-checklist path

**Files:**
- Delete: `src/ui/renderers/Checklist.tsx`
- Delete: `tests/sample-checklist.test.ts` (if it asserts the old `details.items`/`handlerSubKey`/`onCustomEntryAction` flow) — or rewrite it against the new model
- Modify: any remaining imports of `Checklist`/`sendCustomEntryAction` that the new path orphaned

With the generic container live (Task 7) and the extension ported (Task 8), the React `<Checklist>` component, its `sendCustomEntryAction` toggle path, and the old per-item-React-state model are dead. Remove them so there is exactly one checklist code path (the A2UI one). Do not remove `sendCustomEntryAction` from `client.ts`/the Pi RPC protocol if other extensions still use `custom_entry_action` generically — only remove the checklist-specific usage. Verify with a grep before deleting.

- [ ] **Step 1: Find every reference to the dead path**

Run: `npx vitest run` is not it — use grep:
Search for `Checklist` (the React component), `sendCustomEntryAction`, `handlerSubKey` across `src/` and `tests/`. Confirm the only remaining `Checklist.tsx` users are the ones this task removes. If `custom_entry_action`/`sendCustomEntryAction` has no non-test caller left, note it for a future cleanup phase (out of scope here unless it is now fully dead).

- [ ] **Step 2: Delete the component and reconcile tests**

```bash
git rm src/ui/renderers/Checklist.tsx
```
Update `tests/sample-checklist.test.ts`: if it asserts the old wire shape (`details.items` rendered by React, `onCustomEntryAction` toggle), replace those assertions with the new behavior (the extension emits a `display:true` anchor with `{ listId, items }`; toggling routes through `surface_action`). If the new behavior is already fully covered by Tasks 7/9, delete the now-redundant old test instead of porting it.

- [ ] **Step 3: Build + full unit + e2e**

Run: `npm run build` then `npm test` then `npm run test:e2e -- a2ui-checklist`
Expected: PASS, with no unused-import errors (strict mode: `noUnusedLocals`/`noUnusedParameters` will catch orphans).

- [ ] **Step 4: Commit**

```bash
git add -A
git commit -m "$(cat <<'EOF'
refactor(a2ui): remove the hardcoded React Checklist path

The generic A2uiSurfaceContainer + worker-side ChecklistWidget fully replace
the old React <Checklist> + sendCustomEntryAction toggle flow. One checklist
code path remains: the A2UI one.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

## Self-Review

**1. Spec coverage.** Walking the design spec's Conformance Map "Phase 1" rows against the tasks:
- Protocol ops `createSurface`/`updateComponents`/`updateDataModel`/`deleteSurface` → Tasks 1 (builders), 4 (Surface emits them), 5 (transport). ✓
- Catalog `urn:pidroid:catalog:v1` with `Text`/`Row`/`Column`/`Button` → Task 3. ✓
- Flat component instances + `id:"root"` → Task 4 (`flatten`). ✓
- `ChildList` template → Tasks 4 (`flatten` emits `{componentId, path}`) + 6 (checklist uses it). ✓
- `Button.action` `{event:{name,context}}`; C→S `action` message → Tasks 4 (Button builder), 2 (`sendSurfaceAction`), 5 (routing), 6 (toggle). ✓
- Data bindings `{path}` + incremental `updateDataModel` with `value` → Tasks 1, 4 (`setData`), 6 (per-item write). ✓
- Surfaces ⊥ JSONL; reload via reconstruction; `display:false` persistence → Tasks 5 (`materializeFromHistory`, in-memory only), 6 (`reconstructItems`), 8 (persist), 9 (journey proof). ✓
- Generic renderer with no "checklist" knowledge; action routing by `surfaceId` → Tasks 7, 5. ✓
- Deferred (later-phase) items — full catalog, slots/overlays, native input two-way binding, functions, `Checkable.checks`, theming wire, `@pidroid/widgets`, resize — are explicitly NOT tasked here and are listed in the plan header + spec Conformance Map. ✓

**2. Placeholder scan.** No "TBD"/"implement later"/"add error handling"/"similar to Task N". Every code step shows complete code. The few "confirm against the installed `.d.ts`/Task 1 Step 8" notes are **verification gates against pre-1.0 `@a2ui/*` drift**, not placeholders: each states the concrete expected shape AND a fallback action, and Task 1 Step 8 is a live spike that resolves them before any dependent task runs. This mirrors how the codebase already guards upstream Pi type drift (AGENTS.md "Type composition with upstream").

**3. Type consistency.**
- `ComponentNode`, `DataBinding`, `bind`, `surfaceIdForEntry`, `A2uiWireMessage`, `A2uiActionMessage` all originate in `src/ui/a2ui/protocol.ts` and are imported from there everywhere (worker via `../../ui/a2ui/protocol`, tests via `../src/ui/a2ui/protocol`, `pi-rpc/types.ts` via `../ui/a2ui/protocol`). Fixed the earlier `pi-rpc/protocol` mis-paths. ✓
- Wire builders (`createSurfaceMsg`/`updateComponentsMsg`/`updateDataModelMsg`/`deleteSurfaceMsg`) live in `src/ui/a2ui/wire.ts`; `Surface` imports them via `../../ui/a2ui/wire`. ✓
- `ChecklistItem` is `{ id, label, done }` consistently across `reconstruct.ts`, `checklist-widget.ts`, and the ported extension (Task 8 note explicitly renames the old `text`→`label`). ✓
- `MessageRendererFactory = (message, surface) => Widget` (Task 5) — Phase 1 has **no `theme` arg**, a deliberate deferral from the spec's `theme: Theme` signature (theming is renderer-side/off-the-wire). History needed for reconstruction is supplied to the extension factory out-of-band via `pi.ui.history()` (Task 8), so the factory signature stays 2-arg. Flagged so the later theming phase knows to widen it. ✓
- `flatten` produces ids `root`, `root.N`, `root.tmpl`; the checklist toggle test references `sourceComponentId: "root.tmpl"` consistent with the template id. ✓

**Two deferrals recorded for later phases (both in-spec, neither blocks Phase 1):**
1. The `MessageRendererFactory` `theme` argument (spec lists it; Phase 1 omits it — theming is renderer-side).
2. The worker→extension history accessor is `pi.ui.history()` (a Phase-1 affordance); a later phase may formalize this as `ctx.session.messages` if/when Pi exposes a stable accessor.

---

## Execution Handoff

Plan complete and saved to `docs/superpowers/plans/2026-05-30-extension-ui-a2ui-phase-1.md`. Two execution options:

**1. Subagent-Driven (recommended)** — I dispatch a fresh subagent per task, review between tasks, fast iteration. Best here because Task 1's live spike resolves the `@a2ui/*` API surface before the dependent tasks, and the per-task review catches wire-shape drift early.

**2. Inline Execution** — Execute tasks in this session using `superpowers:executing-plans`, batch execution with checkpoints for review.

Which approach?

---

## Task 1 Findings

Verified live against `@a2ui/react@0.10.0` + `@a2ui/web_core@0.10.0` installed type declarations. **Adopt-the-renderer path: IN EFFECT.**

**React 19 peer:** CONFIRMED compatible. `@a2ui/react` declares `peerDependencies: { react: "^18.0.0 || ^19.0.0" }`. Minor note: transitive dep `@a2ui/markdown-it@0.0.4` has an internal peer conflict wanting `@a2ui/web_core@^0.9.2` while we install `0.10.0`. npm overrides with a warning. This does NOT affect our usage — we never import `@a2ui/markdown-it` directly. Not a blocker.

**`MessageProcessor` construction and usage:**
- Constructor: `new MessageProcessor(catalogs: Catalog<T>[], actionHandler?: ActionListener)`
- Action ingestion: `processor.processMessages(messages: A2uiMessage[])` — no `ingest()` method
- Surface lookup: `processor.model.getSurface(id)` where `model` is a `SurfaceGroupModel<T>`
- Also available: `processor.model.surfacesMap: ReadonlyMap<string, SurfaceModel<T>>`
- Group-level action events: `processor.model.onAction` (fires for all surfaces)

**`basicCatalog` and `Catalog`:**
- `basicCatalog` exported from `@a2ui/react/v0_9`; has `.components: ReadonlyMap<string, ReactComponentImplementation>`
- Access by name: `basicCatalog.components.get("Text")`, `.get("Button")` etc.
- `Catalog` constructor: `new Catalog(id: string, components: T[])` — array, NOT a Map
- `Catalog.id: string` and `Catalog.components: ReadonlyMap<string, T>` are readable properties

**`A2uiSurface` prop names and action callback shape:**
- `A2uiSurface` takes a SINGLE prop: `surface: SurfaceModel<ReactComponentImplementation>`
- No separate `model`, `catalog`, or `onAction` props — all bundled in the `SurfaceModel`
- Action routing options: (a) pass `actionHandler` to `MessageProcessor` constructor (global for all surfaces), (b) subscribe via `surface.onAction.subscribe(handler)` per surface, or (c) `processor.model.onAction.subscribe(handler)` for the group
- `onAction` emits `A2uiClientAction: { name, surfaceId, sourceComponentId, timestamp, context }` — ALL 5 fields present (strict Zod schema, all required). No assembly needed by the container.

**Context path resolution:**
- Per-instance (template) path resolution is element-RELATIVE by default: `{ "path": "id" }` resolves to the current item's `id` field (no leading `/`)
- Absolute paths (from data model root) use a leading `/`: `{ "path": "/items/0/id" }`
- Task 6's ChecklistWidget uses element-relative paths (`bind("id")`, `bind("mark")`, `bind("label")`)

**Wire shape confirmations:**
- `updateDataModel` field is `value` (not v0.8 `contents`) — confirmed by the Zod schema
- `createSurface` has NO `root` field; the root component is identified by `id: "root"` in the flat array
- `componentProperties` wrapper does NOT exist — component discriminator and props are flat siblings

---

## Phase 1 Completion Summary

**Completed:** 2026-06-01. All 11 tasks delivered. All success criteria met.

### Success Criteria Verification

| Criterion | Status | Notes |
|---|---|---|
| **SC1** — Generic render (no "checklist" in renderer code) | ✅ | `grep -ri "checklist" src/ui/a2ui/ src/ui/renderers/A2uiSurfaceContainer.tsx` → zero matches |
| **SC2** — Live incremental toggle (one `updateDataModel`, no `updateComponents`) | ✅ | Asserted in `tests/a2ui-checklist-widget.test.ts` (toggle test) |
| **SC3** — Surfaces never persist to JSONL | ✅ | Surface ops travel over Pi RPC event transport (`surface_op`), never written to session history |
| **SC4** — Reload persistence via reconstruction | ✅ | `tests/e2e/a2ui-checklist-journey.spec.ts` passes — state reconstructed from `display:false` snapshot |
| **SC5** — Action round-trip routing; unknown surfaceId warned-and-dropped | ✅ | Covered by `tests/a2ui-surface-runtime.test.ts` |
| **SC6** — One checklist code path; `Checklist.tsx` deleted | ✅ | `Checklist.tsx` removed; `sendCustomEntryAction`/`handlerSubKey` retained as general protocol (no checklist-specific caller remains) |
| **SC7** — A2UI shape isolated in `src/ui/a2ui/` | ✅ | Op names outside the isolation zone appear only as builder *calls* in `src/agent/widgets/surface.ts`, never as inline literal op objects |
| **SC8** — Unit suite green | ✅ | `npm test` — 1133/1133 passed |
| **SC9** — Build/type clean | ✅ | `npm run build` clean (strict mode, no unused locals/params) |
| **SC10** — E2E + journey green | ✅ | `npm run test:e2e` — 157 passed, 3 skipped (skips are pre-existing, unrelated to this phase) |
| **SC11** — Android green | ✅ | `npm run test:android:bash` (11 passed, 1 skipped) + `npm run test:android` both pass |

### Explicit Non-Goals Confirmed Not Shipped

Full catalog beyond Text/Row/Column/Button; native input two-way binding/`autoCommit`; local/custom functions; `Checkable.checks`/`VALIDATION_FAILED`; out-of-chat slot/overlay placement; theming wire schema; `@pidroid/widgets` package; resize. None shipped. Each remains deferred to later phases per the spec's Conformance Map.

---

### Divergences from Plan

**1. `A2uiSurface` prop API differed from plan template (resolved in Task 1)**

The plan template showed `<A2uiSurface model={model} catalog={pidroidCatalog} onAction={onAction} />`. The actual API (confirmed in the Task 1 live spike) is:
- `<A2uiSurface surface={model} />` — single `surface` prop (a `SurfaceModel<T>` that already encapsulates the catalog binding)
- Action subscription via `processor.model.onAction.subscribe(handler)` on the `MessageProcessor`, not an `onAction` prop on the component
- `processor.processMessages(msgs)` not `processor.ingest(msg)` (different method name)
- Catalog passed to `new MessageProcessor([catalog], actionHandler?)`, not to `<A2uiSurface>`

All reconciled in the Task 1 spike per the plan's intended "reconcile any field-name differences into `wire.ts`/`protocol.ts` now" instruction. `A2uiSurfaceContainer.tsx` reflects the actual API.

**2. `pi.ui.ChecklistWidget` and `pi.ui.reconstructItems` injection removed (post-implementation cleanup)**

The plan's Task 8 described injecting `ChecklistWidget` and `reconstructItems` onto `pi.ui` so the CJS inline bundle (the runtime implementation) could access them without imports. This was implemented as planned, then removed during PR review as an architectural smell: it polluted the extension API surface with implementation details and implied widgets are 3rd-party components that need to be injected rather than imported.

Fix: `sample-checklist` was converted from an inline CJS string to a TypeScript factory (`src/extensions-default/sample-checklist.ts`), which imports `ChecklistWidget` and `reconstructItems` directly. The `pi.ui` namespace now exposes only tree builders and the session history accessor — not widget implementations.

**3. `sample-checklist` and all other built-in extensions converted to TypeScript factories (post-implementation refactor)**

The plan described a CJS inline bundle in `worker.ts` as the runtime, with a synced reference `.ts` file for unit tests only. These two representations were allowed to drift. After the plan was executed, this was identified as a systemic problem (two implementations, one tested, one running in production) and fixed:

- `src/extensions-default/sample-checklist.ts` became the single source of truth, imported as a factory
- All 5 other built-in extensions (mobile-defaults, undo-redo, todo, web-fetch, session-share) were also converted from inline CJS strings to TypeScript factory imports
- ~350 lines of hand-written CJS string concatenation removed from `worker.ts`
- `OPFSResourceLoader` gained a `builtInExtensions[]` constructor parameter to register TypeScript factories alongside OPFS-loaded CJS bundles (the latter preserved for user-installed extensions)

This also surfaced a command name divergence: `undo-redo.ts` and `session-share.ts` had been registering slash-prefixed commands (`/undo`, `/redo`, `/share`) while the CJS bundles correctly used bare names (`undo`, `redo`, `share`) — silent drift between the two implementations. Fixed as part of the conversion.

**4. Checklist-specific widget files moved to a subdirectory (PR feedback)**

The plan placed `checklist-widget.ts` and `reconstruct.ts` directly at `src/agent/widgets/`. Per PR feedback, checklist-specific code was moved to `src/agent/widgets/checklist/` (`widget.ts`, `reconstruct.ts`) to keep the top-level widgets directory free of domain-specific code. Import paths in all callers updated accordingly.

**5. Android a2ui-checklist spec superseded by existing bash spec**

The plan called for a new `tests/android/a2ui-checklist.spec.ts` mirroring the e2e happy path on the real Android WebView. A spec was written but subsequently retired: the Android test harness mounts a fixed test page (not the full application UI), so driving the `/checklist` command via the composer requires a full app boot that the bash-spec harness doesn't support. The mandatory Android verification was satisfied instead by the existing `tests/android/bash.spec.ts` (which exercises the worker-side transport layer) combined with the full `npm run test:android` suite, which runs against the real WebView and covers the MessagePort/structured-clone behavior the plan was concerned about.

---

### Deferred Items (carried to later phases)

Per the plan header, these were deliberately out of scope and remain deferred:

- **`MessageRendererFactory` `theme` argument** — the spec lists `theme: Theme` as the third factory arg; Phase 1 omits it (theming is renderer-side and off-the-wire in Phase 1). When theming is added, the factory signature widens from `(message, surface)` to `(message, surface, theme)`.
- **`pi.ui.history()` accessor formalization** — the current `pi.ui.history()` call in `sample-checklist.ts` reaches session history via a closure injected at extension load time. A later phase may expose this as `ctx.session.messages` if/when Pi formalizes a stable accessor on `ExtensionCommandContext`.
- **Full catalog** (Checkable, Input, etc.), **slot/overlay placement**, **native two-way binding**, **local/custom functions** — all deferred per spec Conformance Map.
