# A2UI Extension UI — Walking Skeleton Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the PR#5 hardcoded-`<Checklist>` custom-message path with the thinnest possible end-to-end A2UI vertical: a worker-side **Widget** builds an A2UI **Component** tree, the tree travels to the main thread inside the existing `pi.sendMessage` anchor, and a generic `@a2ui/react` renderer (with **no knowledge of "checklist"**) draws it and routes interactions back to the owning extension.

**Architecture:** This skeleton deliberately *reuses* the existing persistence/event/action plumbing rather than building the transient surface-op channel (deferred to a follow-on plan). The A2UI component tree + data model are carried as the `details` of a `pi.sendMessage({ customType: "a2ui", … })` anchor. That anchor already: (a) persists to JSONL, (b) participates in LLM context via its `content` string, (c) is replayed on reload by `messagesFromHistory`, (d) is forwarded live as a `custom_message_appended` event. A new main-thread renderer registered for customType `"a2ui"` feeds the descriptor into a `@a2ui/web_core` `MessageProcessor` and renders `<A2uiSurface>`. A2UI actions (e.g. a `CheckBox` toggle) flow through the renderer's `ActionListener` → the existing `sendCustomEntryAction` Pi RPC → `dispatchCustomEntryAction` → the extension's `onCustomEntryAction` handler → the Widget rebuilds → a fresh `sendMessage` anchor. All third-party A2UI wire-shape specifics are isolated into one verified module (`src/ui/a2ui/wire.ts`, Task 1) so PiDroid code never hardcodes A2UI internals.

**Vocabulary (from the design spec):** A **Component** is a renderer-side A2UI UI primitive (`Text`, `Row`, `Column`, `Button`, `CheckBox`) — names match A2UI verbatim. A **Widget** is a worker-side stateful controller that *builds* Component trees. *Worker-side Widgets build renderer-side Component trees.*

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`), React 19, `@a2ui/react@^0.10.0` + `@a2ui/web_core@^0.10.0` (imported via `/v0_9` subpaths), `zod@^3.25.76` (A2UI peer dep), Vite, Tauri 2.x, vitest (Node env), Playwright, Android emulator. Pi RPC contract in `src/pi-rpc/types.ts`.

**Spec reference:** `docs/superpowers/specs/2026-05-30-extension-ui-a2ui-design.md`. Catalog id is the URN `urn:pidroid:catalog:v1` (DNS-independent — we do not own a domain).

---

## File Structure

**New files:**
- `src/ui/a2ui/descriptor.ts` — the wire type (`A2uiSurfaceDescriptor`) + the PiDroid-internal `ComponentNode` union. Pure types + a runtime type-guard. Shared by worker and main thread, so it must import nothing platform-specific.
- `src/ui/a2ui/wire.ts` — **the single A2UI-coupling point.** Translates an `A2uiSurfaceDescriptor` into the array of `@a2ui/web_core` `/v0_9` wire messages (`createSurface` / `updateComponents` / `updateDataModel`). Verified end-to-end in Task 1.
- `src/ui/a2ui/catalog.ts` — builds the `urn:pidroid:catalog:v1` `Catalog` from `@a2ui/react`'s `basicCatalog` subset (`Text`, `Row`, `Column`, `Button`, `CheckBox`). The renderer's only catalog.
- `src/ui/renderers/A2uiMessage.tsx` — main-thread renderer for customType `"a2ui"`. Descriptor → `MessageProcessor` → `<A2uiSurface>`, with an `ActionListener` that maps A2UI actions onto `sendCustomEntryAction`.
- `src/agent/widgets/surface.ts` — worker-side `Surface` handle + `render(surface, tree)` helper + the `ComponentTree` builder functions (`Text`, `Row`, `Column`, `Button`, `CheckBox`).
- `src/agent/widgets/widget.ts` — the `Widget` interface + `WidgetFactory` type.
- `src/agent/widgets/checklist-widget.ts` — `ChecklistWidget`: builds a checklist Component tree, handles `toggle` actions.
- Tests: `tests/a2ui-descriptor.test.ts`, `tests/a2ui-wire.test.ts`, `tests/a2ui-surface.test.ts`, `tests/checklist-widget.test.ts`, `tests/e2e/a2ui-checklist.spec.ts`, `tests/e2e/a2ui-checklist-journey.spec.ts`, `tests/android/a2ui-checklist.spec.ts`.

**Modified files:**
- `package.json` — add `@a2ui/react`, `@a2ui/web_core`, `zod`.
- `vite.config.ts` — add `optimizeDeps.include` for the A2UI `/v0_9` subpaths; import A2UI CSS path is handled in `A2uiMessage.tsx`.
- `src/ui/renderers/builtins.tsx` — register the `"a2ui"` renderer (keep `"checklist"` during transition; remove in Task 9).
- `src/extensions-default/sample-checklist.ts` — rewrite to use `ChecklistWidget` and emit customType `"a2ui"`.
- `src/agent/worker.ts` — replace the inline `sampleChecklistJsBundle` with the A2UI-emitting version (lines ~695-756).

**Unchanged (relied upon as-is):** `src/pi-rpc/client.ts` (`sendCustomEntryAction`), `src/agent/pi-rpc-server.ts` (`custom_message_appended` emission + `custom_entry_action` dispatch), `src/agent/extension-host.ts` (`wrapPiForExtension` injects `__pidroidExt` when `details.handlerSubKey` is present), `src/ui/ChatView.tsx` (`custom_message_appended` handler + `messagesFromHistory`), `src/ui/renderers/CustomMessage.tsx` (registry dispatch), `src/ui/message-renderer-registry.ts`.

---

## Wire contract (the one shape everything agrees on)

`src/ui/a2ui/descriptor.ts` defines what the worker emits and the renderer consumes. It is the `details` of a `pi.sendMessage({ customType: "a2ui", … })`:

```ts
// PiDroid-internal Component node. Intentionally NOT an A2UI type — the A2UI
// wire shape is an implementation detail isolated in wire.ts. Keeping our own
// node type means worker code and unit tests never import @a2ui/*.
export type ComponentNode =
  | { id: string; type: "Text"; props: { text: string; variant?: string } }
  | { id: string; type: "Row"; props: { children: string[] } }
  | { id: string; type: "Column"; props: { children: string[] } }
  | { id: string; type: "Button"; props: { label: string; action?: A2uiAction } }
  | { id: string; type: "CheckBox"; props: { label: string; value: boolean; action?: A2uiAction } };

export interface A2uiAction {
  /** Action name the renderer reports and the worker routes on (e.g. "toggle"). */
  name: string;
  /** Opaque payload echoed back to the worker as the action context. */
  context?: unknown;
}

export interface A2uiSurfaceDescriptor {
  surfaceId: string;
  catalogId: string; // always "urn:pidroid:catalog:v1" for now
  root: string; // id of the root ComponentNode
  components: ComponentNode[];
  /** Present → interactive (actions routed). Absent → display-only. */
  handlerSubKey?: string;
  /** Injected by wrapPiForExtension when handlerSubKey is present. */
  __pidroidExt?: string;
}
```

`PIDROID_CATALOG_ID = "urn:pidroid:catalog:v1"` is exported from `descriptor.ts` and used everywhere.

---

### Task 1: A2UI dependency install + integration spike (the de-risking task)

**Why first:** every later renderer task copies the exact `@a2ui/web_core` / `@a2ui/react` `/v0_9` call shapes this task pins down by *running* them. The design spec adopted these packages on research evidence; this task converts that evidence into a verified, committed `wire.ts` + a green test that actually mounts a surface. If the integration fails, the documented fallback (a thin PiDroid renderer interpreting `ComponentNode` directly) is recorded here and the plan continues with that substituted for `A2uiSurface` in Task 6 — no other task changes.

**Files:**
- Modify: `package.json`
- Modify: `vite.config.ts:223-287` (add `optimizeDeps`)
- Create: `src/ui/a2ui/descriptor.ts`
- Create: `src/ui/a2ui/wire.ts`
- Test: `tests/a2ui-wire.test.ts`

- [ ] **Step 1: Install the A2UI packages and the zod peer dep**

Run:
```bash
npm install @a2ui/react@^0.10.0 @a2ui/web_core@^0.10.0 zod@^3.25.76
```
Expected: three entries added under `dependencies` in `package.json`; `npm ls @a2ui/react @a2ui/web_core zod` resolves with no peer-dep errors. If `@a2ui/react` reports an unmet React peer, confirm it lists `react: ^18 || ^19` — React 19 is supported per research; if it does NOT, STOP and report (this is the one assumption that, if wrong, invalidates the adopt-the-renderer decision).

- [ ] **Step 2: Add the A2UI `/v0_9` subpaths to Vite optimizeDeps**

`@a2ui/web_core` is ESM-only and its bare default export is the older `v0_8` API; we must always import the `/v0_9` subpath. Pre-bundling avoids dev-server resolution surprises. Add an `optimizeDeps` block to the config object in `vite.config.ts` (alongside `base`, `define`, `resolve`):

```ts
  optimizeDeps: {
    include: [
      "@a2ui/react/v0_9",
      "@a2ui/web_core/v0_9",
      "zod",
    ],
  },
```

- [ ] **Step 3: Create the shared descriptor module**

Create `src/ui/a2ui/descriptor.ts` with the full content from the "Wire contract" section above, plus:

```ts
export const PIDROID_CATALOG_ID = "urn:pidroid:catalog:v1";

/** Runtime guard: does this unknown blob look like an A2uiSurfaceDescriptor? */
export function isA2uiSurfaceDescriptor(d: unknown): d is A2uiSurfaceDescriptor {
  if (d === null || typeof d !== "object") return false;
  const o = d as Record<string, unknown>;
  return (
    typeof o["surfaceId"] === "string" &&
    typeof o["catalogId"] === "string" &&
    typeof o["root"] === "string" &&
    Array.isArray(o["components"])
  );
}
```

- [ ] **Step 4: Write the failing wire-translation test**

Create `tests/a2ui-wire.test.ts`. This test pins the contract of `descriptorToWireMessages` (our descriptor → A2UI `/v0_9` ops). It asserts our *intent* (one createSurface, one updateComponents, both tagged with the surfaceId and our catalog id) without over-fitting A2UI's exact field names — the live render in Step 7 is what proves the field names are right.

```ts
import { describe, it, expect } from "vitest";
import { descriptorToWireMessages } from "../src/ui/a2ui/wire";
import { PIDROID_CATALOG_ID, type A2uiSurfaceDescriptor } from "../src/ui/a2ui/descriptor";

const descriptor: A2uiSurfaceDescriptor = {
  surfaceId: "s1",
  catalogId: PIDROID_CATALOG_ID,
  root: "root",
  components: [
    { id: "root", type: "Column", props: { children: ["t1"] } },
    { id: "t1", type: "Text", props: { text: "hello" } },
  ],
};

describe("descriptorToWireMessages", () => {
  it("emits a createSurface then an updateComponents, both v0.9 and surface-scoped", () => {
    const msgs = descriptorToWireMessages(descriptor);
    expect(msgs.length).toBeGreaterThanOrEqual(2);
    for (const m of msgs) expect(m.version).toBe("v0.9");
    const create = msgs.find((m) => "createSurface" in m);
    const update = msgs.find((m) => "updateComponents" in m);
    expect(create).toBeDefined();
    expect(update).toBeDefined();
    expect(JSON.stringify(create)).toContain("s1");
    expect(JSON.stringify(create)).toContain(PIDROID_CATALOG_ID);
    expect(JSON.stringify(update)).toContain("hello");
  });
});
```

- [ ] **Step 5: Run the test to verify it fails**

Run: `npx vitest run tests/a2ui-wire.test.ts`
Expected: FAIL — `Cannot find module '../src/ui/a2ui/wire'`.

- [ ] **Step 6: Write `wire.ts` and a throwaway render harness; pin the exact A2UI shapes by running them**

Create `src/ui/a2ui/wire.ts`. Implement `descriptorToWireMessages` by translating each `ComponentNode` into the A2UI `/v0_9` component-instance shape. **Confirm the exact `updateComponents` / `createSurface` field names and the component-instance JSON by reading the installed types** at `node_modules/@a2ui/web_core/dist/v0_9/*.d.ts` before writing — do not guess. The structure below is the research-derived starting point; reconcile any field-name differences against those `.d.ts` files and adjust this function (this is the single place that knows A2UI's shape):

```ts
import type { A2uiSurfaceDescriptor, ComponentNode } from "./descriptor";

/** A v0.9 server→client wire message. Shape verified against @a2ui/web_core types. */
export interface A2uiWireMessage {
  version: "v0.9";
  createSurface?: { surfaceId: string; catalogId: string; root: string };
  updateComponents?: { surfaceId: string; components: unknown[] };
  updateDataModel?: { surfaceId: string; contents: Record<string, unknown> };
}

function nodeToInstance(node: ComponentNode): unknown {
  // Reconcile this mapping with node_modules/@a2ui/web_core/dist/v0_9 types.
  // The research-derived shape is { id, componentProperties: { <Type>: <props> } }.
  return { id: node.id, componentProperties: { [node.type]: node.props } };
}

export function descriptorToWireMessages(d: A2uiSurfaceDescriptor): A2uiWireMessage[] {
  return [
    { version: "v0.9", createSurface: { surfaceId: d.surfaceId, catalogId: d.catalogId, root: d.root } },
    { version: "v0.9", updateComponents: { surfaceId: d.surfaceId, components: d.components.map(nodeToInstance) } },
  ];
}
```

Then, in a scratch buffer (do NOT commit this harness), wire a `MessageProcessor` from `@a2ui/web_core/v0_9` with the catalog you'll build in Task 2 (or, for this spike, `basicCatalog` directly), call `processMessages(descriptorToWireMessages(descriptor))`, mount `<A2uiSurface surface={processor.model.getSurface("s1")} />` from `@a2ui/react/v0_9` in a Playwright-driven page, and confirm "hello" renders. The goal is to *observe* the correct method names (`processMessages`, `model.getSurface` / `model.surfacesMap`, the `A2uiSurface` prop name) and correct any drift in `wire.ts`. Record the verified call sequence as a comment block at the top of `wire.ts`.

- [ ] **Step 7: Run the test to verify it passes**

Run: `npx vitest run tests/a2ui-wire.test.ts`
Expected: PASS.

- [ ] **Step 8: Document the spike outcome in the plan**

Append a short "Task 1 findings" note to this plan file recording: confirmed React-19 peer range, the exact `MessageProcessor` construction + `processMessages` + surface-lookup calls, the `A2uiSurface` prop name, and whether the adopt-the-renderer path or the thin-fallback path is in effect for Task 6.

- [ ] **Step 9: Commit**

```bash
git add package.json package-lock.json vite.config.ts src/ui/a2ui/descriptor.ts src/ui/a2ui/wire.ts tests/a2ui-wire.test.ts docs/superpowers/plans/2026-05-30-extension-ui-a2ui-walking-skeleton.md
git commit -m "$(cat <<'EOF'
feat(a2ui): install @a2ui renderer and pin v0.9 wire translation

Add @a2ui/react + @a2ui/web_core (/v0_9) + zod peer, the shared
A2uiSurfaceDescriptor/ComponentNode contract, and descriptorToWireMessages
verified against a live A2uiSurface render.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 2: The PiDroid catalog (`urn:pidroid:catalog:v1`)

**Files:**
- Create: `src/ui/a2ui/catalog.ts`
- Test: covered by the render path (Task 6) + an existence unit test below.
- Test: `tests/a2ui-wire.test.ts` (extend)

- [ ] **Step 1: Write the failing catalog test**

Append to `tests/a2ui-wire.test.ts`:

```ts
import { pidroidCatalog } from "../src/ui/a2ui/catalog";

describe("pidroidCatalog", () => {
  it("is registered under the PiDroid URN and exposes the skeleton primitives", () => {
    expect(pidroidCatalog.id).toBe(PIDROID_CATALOG_ID);
    for (const type of ["Text", "Row", "Column", "Button", "CheckBox"]) {
      expect(pidroidCatalog.components.has(type)).toBe(true);
    }
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/a2ui-wire.test.ts -t pidroidCatalog`
Expected: FAIL — `Cannot find module '../src/ui/a2ui/catalog'`.

- [ ] **Step 3: Build the catalog from basicCatalog's subset**

Create `src/ui/a2ui/catalog.ts`. **Confirm `Catalog`'s constructor signature and `basicCatalog.components`'s accessor** against `node_modules/@a2ui/react/dist/v0_9/*.d.ts` and `node_modules/@a2ui/web_core/dist/v0_9/*.d.ts` before finalizing (research says `new Catalog(id, components[], functions?, themeSchema?)` and `basicCatalog.components` is a `Map`). Re-export only the five primitives the skeleton needs:

```ts
import { Catalog } from "@a2ui/web_core/v0_9";
import { basicCatalog } from "@a2ui/react/v0_9";
import { PIDROID_CATALOG_ID } from "./descriptor";

const SKELETON_TYPES = ["Text", "Row", "Column", "Button", "CheckBox"] as const;

const components = SKELETON_TYPES.map((type) => {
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

Note: `pidroidCatalog.components` exposes the same `Map` API the test asserts on. If `Catalog` does not expose `.components`/`.id` as readable properties, adjust the test in Step 1 to the actual accessors found in the `.d.ts` (keep the assertion intent: URN id + five primitives present).

- [ ] **Step 4: Run the test to verify it passes**

Run: `npx vitest run tests/a2ui-wire.test.ts -t pidroidCatalog`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/a2ui/catalog.ts tests/a2ui-wire.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): build urn:pidroid:catalog:v1 from basicCatalog subset

Re-export Text/Row/Column/Button/CheckBox under the PiDroid URN so the
catalog id is the stability boundary, insulated from A2UI pre-1.0 churn.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 3: Worker-side Surface handle + ComponentTree builders

**Why:** the Widget never touches the wire or `pi`. It builds a `ComponentTree` with the builder helpers and calls `render(surface, tree)`; the `Surface` is the only thing that knows how the tree leaves the worker. For the in-chat skeleton, `Surface.commit()` calls a provided `emit(descriptor)` callback (which the extension wires to `pi.sendMessage`). This is the seam where the future transient channel slots in without changing Widget code.

**Files:**
- Create: `src/agent/widgets/surface.ts`
- Test: `tests/a2ui-surface.test.ts`

- [ ] **Step 1: Write the failing Surface/builders test**

Create `tests/a2ui-surface.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { Surface, render, Text, Row, Column, Button, CheckBox } from "../src/agent/widgets/surface";
import { PIDROID_CATALOG_ID, type A2uiSurfaceDescriptor } from "../src/ui/a2ui/descriptor";

describe("Surface + builders", () => {
  it("render() flattens a tree into a descriptor and emits it", () => {
    let emitted: A2uiSurfaceDescriptor | undefined;
    const surface = new Surface("s1", "list-1", (d) => { emitted = d; });

    render(
      surface,
      Column([
        Text("My list"),
        Row([CheckBox("milk", false, { name: "toggle", context: { itemId: 1 } }), Text("milk")]),
      ]),
    );

    expect(emitted).toBeDefined();
    expect(emitted!.surfaceId).toBe("s1");
    expect(emitted!.catalogId).toBe(PIDROID_CATALOG_ID);
    expect(emitted!.handlerSubKey).toBe("list-1");
    // Root is a Column referencing two children; every referenced id resolves.
    const byId = new Map(emitted!.components.map((c) => [c.id, c]));
    const root = byId.get(emitted!.root);
    expect(root?.type).toBe("Column");
    if (root?.type === "Column") {
      for (const childId of root.props.children) expect(byId.has(childId)).toBe(true);
    }
    // The CheckBox carries the toggle action.
    const cb = emitted!.components.find((c) => c.type === "CheckBox");
    expect(cb?.type === "CheckBox" && cb.props.action?.name).toBe("toggle");
  });

  it("updateDataModel and delete are no-throw on the in-chat surface", () => {
    const surface = new Surface("s2", "list-2", () => {});
    expect(() => surface.updateDataModel("/x", 1)).not.toThrow();
    expect(() => surface.delete()).not.toThrow();
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/a2ui-surface.test.ts`
Expected: FAIL — `Cannot find module '../src/agent/widgets/surface'`.

- [ ] **Step 3: Implement Surface + builders**

Create `src/agent/widgets/surface.ts`. The builders return a small intermediate tree; `render` assigns ids by depth-first walk and flattens to `ComponentNode[]`.

```ts
import {
  PIDROID_CATALOG_ID,
  type A2uiAction,
  type A2uiSurfaceDescriptor,
  type ComponentNode,
} from "../../ui/a2ui/descriptor";

// Intermediate (un-flattened) tree the builders produce. Ids are assigned by render().
export type TreeNode =
  | { type: "Text"; text: string; variant?: string }
  | { type: "Row"; children: TreeNode[] }
  | { type: "Column"; children: TreeNode[] }
  | { type: "Button"; label: string; action?: A2uiAction }
  | { type: "CheckBox"; label: string; value: boolean; action?: A2uiAction };

export type ComponentTree = TreeNode;

export const Text = (text: string, variant?: string): TreeNode => ({ type: "Text", text, variant });
export const Row = (children: TreeNode[]): TreeNode => ({ type: "Row", children });
export const Column = (children: TreeNode[]): TreeNode => ({ type: "Column", children });
export const Button = (label: string, action?: A2uiAction): TreeNode => ({ type: "Button", label, action });
export const CheckBox = (label: string, value: boolean, action?: A2uiAction): TreeNode => ({
  type: "CheckBox",
  label,
  value,
  action,
});

export type EmitFn = (descriptor: A2uiSurfaceDescriptor) => void;

/**
 * The in-chat Surface handle. updateComponents accumulates the latest component
 * list and emits a complete descriptor (the sendMessage anchor is the unit of
 * persistence, so each commit carries the full tree). updateDataModel/delete are
 * accepted no-ops in the skeleton — the data-binding and overlay-teardown paths
 * land with the transient surface channel in a follow-on plan.
 */
export class Surface {
  constructor(
    readonly surfaceId: string,
    private readonly handlerSubKey: string,
    private readonly emit: EmitFn,
  ) {}

  updateComponents(components: ComponentNode[], root: string): void {
    this.emit({
      surfaceId: this.surfaceId,
      catalogId: PIDROID_CATALOG_ID,
      root,
      components,
      handlerSubKey: this.handlerSubKey,
    });
  }

  updateDataModel(_path: string, _value: unknown): void {
    // Skeleton no-op; full data-binding lands with the transient channel.
  }

  delete(): void {
    // Skeleton no-op; overlay teardown lands with the transient channel.
  }
}

/** Flatten a builder tree into a ComponentNode[] with stable ids and call updateComponents. */
export function render(surface: Surface, tree: ComponentTree): void {
  const out: ComponentNode[] = [];
  let counter = 0;
  const walk = (node: TreeNode): string => {
    const id = `c${counter++}`;
    switch (node.type) {
      case "Text":
        out.push({ id, type: "Text", props: { text: node.text, ...(node.variant ? { variant: node.variant } : {}) } });
        return id;
      case "Button":
        out.push({ id, type: "Button", props: { label: node.label, ...(node.action ? { action: node.action } : {}) } });
        return id;
      case "CheckBox":
        out.push({
          id,
          type: "CheckBox",
          props: { label: node.label, value: node.value, ...(node.action ? { action: node.action } : {}) },
        });
        return id;
      case "Row":
      case "Column": {
        const childIds = node.children.map(walk);
        out.push({ id, type: node.type, props: { children: childIds } });
        return id;
      }
    }
  };
  const root = walk(tree);
  surface.updateComponents(out, root);
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `npx vitest run tests/a2ui-surface.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/widgets/surface.ts tests/a2ui-surface.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): worker-side Surface handle and Component tree builders

render(surface, tree) flattens builder output into an A2uiSurfaceDescriptor
and emits it; Surface.emit is the seam the transient channel will replace.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 4: Widget interface + ChecklistWidget

**Files:**
- Create: `src/agent/widgets/widget.ts`
- Create: `src/agent/widgets/checklist-widget.ts`
- Test: `tests/checklist-widget.test.ts`

- [ ] **Step 1: Write the Widget interface**

Create `src/agent/widgets/widget.ts` (matches the design spec's interface):

```ts
import type { Surface } from "./surface";

export interface Widget {
  /** Called when the renderer reports an action for this widget's surface. */
  action?(event: string, context: unknown): void;
  /** Called when the widget is torn down (overlay closed / extension reset). */
  dispose?(): void;
}

export type WidgetFactory = (surface: Surface) => Widget;
```

- [ ] **Step 2: Write the failing ChecklistWidget test**

Create `tests/checklist-widget.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { Surface } from "../src/agent/widgets/surface";
import { ChecklistWidget } from "../src/agent/widgets/checklist-widget";
import type { A2uiSurfaceDescriptor } from "../src/ui/a2ui/descriptor";

function collect() {
  const emitted: A2uiSurfaceDescriptor[] = [];
  const surface = new Surface("s1", "groceries", (d) => emitted.push(d));
  return { emitted, surface };
}

describe("ChecklistWidget", () => {
  it("renders one CheckBox per item with a toggle action carrying itemId", () => {
    const { emitted, surface } = collect();
    const w = new ChecklistWidget(surface, "groceries", [
      { id: 1, text: "milk", done: false },
      { id: 2, text: "eggs", done: true },
    ]);
    w.renderNow();

    const last = emitted.at(-1)!;
    const checks = last.components.filter((c) => c.type === "CheckBox");
    expect(checks).toHaveLength(2);
    const milk = checks.find((c) => c.type === "CheckBox" && c.props.label === "milk");
    expect(milk?.type === "CheckBox" && milk.props.value).toBe(false);
    expect(milk?.type === "CheckBox" && (milk.props.action?.context as { itemId: number }).itemId).toBe(1);
  });

  it("toggle action flips the item and re-renders", () => {
    const { emitted, surface } = collect();
    const w = new ChecklistWidget(surface, "groceries", [{ id: 1, text: "milk", done: false }]);
    w.renderNow();
    w.action!("toggle", { itemId: 1 });

    const last = emitted.at(-1)!;
    const milk = last.components.find((c) => c.type === "CheckBox");
    expect(milk?.type === "CheckBox" && milk.props.value).toBe(true);
  });

  it("ignores unknown actions and unknown itemIds", () => {
    const { emitted, surface } = collect();
    const w = new ChecklistWidget(surface, "groceries", [{ id: 1, text: "milk", done: false }]);
    w.renderNow();
    const countAfterRender = emitted.length;
    w.action!("nope", { itemId: 1 });
    w.action!("toggle", { itemId: 999 });
    expect(emitted.length).toBe(countAfterRender);
  });
});
```

- [ ] **Step 3: Run the test to verify it fails**

Run: `npx vitest run tests/checklist-widget.test.ts`
Expected: FAIL — `Cannot find module '../src/agent/widgets/checklist-widget'`.

- [ ] **Step 4: Implement ChecklistWidget**

Create `src/agent/widgets/checklist-widget.ts`:

```ts
import type { Widget } from "./widget";
import { Surface, render, Column, Row, Text, CheckBox } from "./surface";

export interface ChecklistItem {
  id: number;
  text: string;
  done: boolean;
}

export class ChecklistWidget implements Widget {
  constructor(
    private readonly surface: Surface,
    private readonly title: string,
    private items: ChecklistItem[],
  ) {}

  /** Build the current Component tree and emit it through the surface. */
  renderNow(): void {
    render(
      this.surface,
      Column([
        Text(this.title, "h3"),
        ...this.items.map((item) =>
          Row([
            CheckBox(item.text, item.done, { name: "toggle", context: { itemId: item.id } }),
          ]),
        ),
      ]),
    );
  }

  action(event: string, context: unknown): void {
    if (event !== "toggle") return;
    const itemId = (context as { itemId?: number })?.itemId;
    if (itemId === undefined) return;
    const item = this.items.find((i) => i.id === itemId);
    if (!item) return;
    item.done = !item.done;
    this.renderNow();
  }

  /** Human-readable LLM-context string for the sendMessage anchor. */
  contentString(): string {
    return (
      `Checklist '${this.title}':\n` +
      this.items.map((i) => `[${i.done ? "x" : " "}] ${i.text}`).join("\n")
    );
  }
}
```

- [ ] **Step 5: Run the test to verify it passes**

Run: `npx vitest run tests/checklist-widget.test.ts`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add src/agent/widgets/widget.ts src/agent/widgets/checklist-widget.ts tests/checklist-widget.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): Widget interface and ChecklistWidget

ChecklistWidget builds a Column/Row/CheckBox tree, toggles items on the
"toggle" action, and exposes a human-readable LLM-context string.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 5: Main-thread A2uiMessage renderer + action routing

**Why:** this is the generic renderer with no knowledge of "checklist". It takes the descriptor from a `kind:"custom"` ChatEntry of type `"a2ui"`, feeds it to a `MessageProcessor` built on `pidroidCatalog`, renders `<A2uiSurface>`, and routes A2UI actions to `sendCustomEntryAction` using `__pidroidExt` + `handlerSubKey` from the descriptor.

**Files:**
- Create: `src/ui/renderers/A2uiMessage.tsx`
- Modify: `src/ui/renderers/builtins.tsx`
- Test: `tests/e2e/a2ui-checklist.spec.ts` (Playwright — the renderer needs a real DOM + the A2UI runtime)

- [ ] **Step 1: Implement the A2uiMessage renderer**

Create `src/ui/renderers/A2uiMessage.tsx`. Use the **verified** `MessageProcessor` / `A2uiSurface` call shapes recorded in Task 1's findings — the calls below are the research-derived form; reconcile names with Task 1 before finishing. Import the A2UI stylesheet once (side-effect import) so surfaces are styled.

```tsx
import { useMemo } from "react";
import { MessageProcessor } from "@a2ui/web_core/v0_9";
import { A2uiSurface } from "@a2ui/react/v0_9";
import "@a2ui/react/styles";
import { pidroidCatalog } from "../a2ui/catalog";
import { descriptorToWireMessages } from "../a2ui/wire";
import { isA2uiSurfaceDescriptor } from "../a2ui/descriptor";
import { getRpcClientForRenderers } from "./rpc-client-holder";

interface A2uiMessageProps {
  entryId: string;
  data: unknown;
}

export function A2uiMessage({ entryId, data }: A2uiMessageProps) {
  // Build the processor once per descriptor identity. useMemo keyed on entryId +
  // a JSON fingerprint so a new snapshot (new entryId) builds a fresh surface.
  const fingerprint = useMemo(() => {
    try {
      return JSON.stringify(data);
    } catch {
      return String(entryId);
    }
  }, [data, entryId]);

  const surfaceModel = useMemo(() => {
    if (!isA2uiSurfaceDescriptor(data)) {
      console.warn(`[pidroid] <A2uiMessage> malformed descriptor. entryId=${entryId}`);
      return null;
    }
    const descriptor = data;
    const interactive = Boolean(descriptor.handlerSubKey && descriptor.__pidroidExt);

    const processor = new MessageProcessor([pidroidCatalog], (action) => {
      // C→S: map an A2UI action onto the existing custom_entry_action RPC.
      if (!interactive) return;
      const client = getRpcClientForRenderers();
      if (!client) {
        console.error("[pidroid] <A2uiMessage> action with no PiRpcClient registered — wiring bug");
        return;
      }
      client.sendCustomEntryAction({
        entryId,
        extensionName: descriptor.__pidroidExt as string,
        handlerSubKey: descriptor.handlerSubKey as string,
        action: action.name,
        payload: action.context,
      });
    });

    processor.processMessages(descriptorToWireMessages(descriptor));
    return processor.model.getSurface(descriptor.surfaceId) ?? null;
    // fingerprint is the cache key: a new snapshot rebuilds the processor.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fingerprint]);

  if (!surfaceModel) {
    return (
      <div className="msg-a2ui msg-a2ui--malformed" style={{ padding: "8px", color: "var(--fg-muted)", fontFamily: "monospace", fontSize: "0.85em" }}>
        a2ui surface could not be rendered
      </div>
    );
  }
  return (
    <div className="msg-a2ui" style={{ margin: "4px 0" }}>
      <A2uiSurface surface={surfaceModel} />
    </div>
  );
}
```

Note on the `ActionListener` argument shape: research says `A2uiClientAction = { name, surfaceId, sourceComponentId, timestamp, context }`. If Task 1 found different field names, adjust `action.name` / `action.context` here accordingly.

- [ ] **Step 2: Register the renderer for customType "a2ui"**

Edit `src/ui/renderers/builtins.tsx` to add (keep the existing `"checklist"` registration for now):

```tsx
import { A2uiMessage } from "./A2uiMessage";

registerMessageRenderer("a2ui", (data, entryId) => {
  return <A2uiMessage data={data} entryId={entryId} />;
});
```

- [ ] **Step 3: Write the Playwright render+toggle test**

Create `tests/e2e/a2ui-checklist.spec.ts`. Drive the app, run `/checklist milk, eggs` (the Task 6 extension), assert two checkbox rows render via the A2UI surface, click the first, and assert it becomes checked after the round-trip. Use the existing e2e harness conventions (see other `tests/e2e/*.spec.ts` for the app-boot fixture and `PIDROID_MOCK_LLM`/`PIDROID_TEST_SEAM` setup).

```ts
import { test, expect } from "@playwright/test";
import { bootApp } from "./fixtures/boot"; // use the project's existing boot helper

test("a2ui checklist renders and toggles via the generic renderer", async ({ page }) => {
  await bootApp(page);
  await page.getByRole("textbox").fill("/checklist milk, eggs");
  await page.getByRole("textbox").press("Enter");

  const surface = page.locator(".msg-a2ui").last();
  await expect(surface).toBeVisible();
  const boxes = surface.getByRole("checkbox");
  await expect(boxes).toHaveCount(2);
  await expect(boxes.first()).not.toBeChecked();

  await boxes.first().click();
  // The toggle round-trips through the worker and a new snapshot renders.
  await expect(page.locator(".msg-a2ui").last().getByRole("checkbox").first()).toBeChecked();
});
```

> If the project's e2e boot helper differs from `./fixtures/boot`, match the import to whatever `tests/e2e/*.spec.ts` files already use. Do not invent a new harness.

- [ ] **Step 4: Run the e2e test to verify it passes**

Run: `npm run test:e2e -- tests/e2e/a2ui-checklist.spec.ts`
Expected: PASS (after Task 6 lands the extension; if run before Task 6, it fails at the `/checklist` step — run it as the acceptance gate for Task 6).

- [ ] **Step 5: Type-check + commit**

```bash
npm run build
git add src/ui/renderers/A2uiMessage.tsx src/ui/renderers/builtins.tsx tests/e2e/a2ui-checklist.spec.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): generic main-thread A2uiSurface renderer + action routing

Render customType "a2ui" via MessageProcessor(pidroidCatalog) + A2uiSurface;
map A2UI actions onto sendCustomEntryAction using descriptor provenance.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 6: Port the sample-checklist extension to A2UI

**Why:** the extension now owns a `ChecklistWidget` per subKey, wires `pi.sendMessage` as the surface's `emit`, and routes `onCustomEntryAction` → `widget.action`. The customType changes from `"checklist"` to `"a2ui"`. State reconstruction on reload reads back the persisted descriptors.

**Files:**
- Modify: `src/extensions-default/sample-checklist.ts`
- Modify: `src/agent/worker.ts:695-756` (the inline JS bundle that is the runtime-loaded copy)
- Test: `tests/checklist-widget.test.ts` already covers the widget; the extension wiring is covered by the e2e (Task 5 Step 3) + the journey test (Task 7).

- [ ] **Step 1: Rewrite the TypeScript extension source**

Replace `src/extensions-default/sample-checklist.ts` with an A2UI version. It builds a descriptor via the widget but must remain a *single self-contained module* (the worker loads its `?raw` source / JS bundle, so it cannot import the `src/agent/widgets/*` modules at runtime in the bundled copy). Therefore the extension inlines the minimal descriptor-building logic it needs. Keep the `.ts` source and the `worker.ts` JS bundle behaviourally identical (the `.ts` file is the source of truth and the readable reference; the JS bundle in `worker.ts` is the executed copy).

```ts
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { PIDROID_CATALOG_ID } from "../ui/a2ui/descriptor";

interface ChecklistItem {
  id: number;
  text: string;
  done: boolean;
}

interface PiDroidExtensionAPI extends ExtensionAPI {
  onCustomEntryAction(
    handler: (event: { subKey: string; action: string; payload: unknown; entryId: string }) => void,
  ): void;
}

function buildDescriptor(subKey: string, items: ChecklistItem[]) {
  const components: Array<{ id: string; type: string; props: Record<string, unknown> }> = [];
  let n = 0;
  const childIds: string[] = [];
  const titleId = `c${n++}`;
  components.push({ id: titleId, type: "Text", props: { text: `Checklist: ${subKey}`, variant: "h3" } });
  childIds.push(titleId);
  for (const item of items) {
    const cbId = `c${n++}`;
    const rowId = `c${n++}`;
    components.push({
      id: cbId,
      type: "CheckBox",
      props: { label: item.text, value: item.done, action: { name: "toggle", context: { itemId: item.id } } },
    });
    components.push({ id: rowId, type: "Row", props: { children: [cbId] } });
    childIds.push(rowId);
  }
  const rootId = `c${n++}`;
  components.push({ id: rootId, type: "Column", props: { children: childIds } });
  return { surfaceId: `surf-${subKey}`, catalogId: PIDROID_CATALOG_ID, root: rootId, components, handlerSubKey: subKey };
}

export function sampleChecklistFactory(pi: ExtensionAPI): void {
  const piX = pi as PiDroidExtensionAPI;
  const lists = new Map<string, ChecklistItem[]>();

  const emit = (subKey: string): void => {
    const items = lists.get(subKey);
    if (!items) return;
    const content =
      `Checklist '${subKey}':\n` + items.map((i) => `[${i.done ? "x" : " "}] ${i.text}`).join("\n");
    piX.sendMessage({
      customType: "a2ui",
      content,
      display: true,
      details: buildDescriptor(subKey, items), // __pidroidExt injected by wrapPiForExtension
    });
  };

  const reconstruct = (ctx: ExtensionContext): void => {
    lists.clear();
    const branch = ctx.sessionManager.getBranch();
    for (const entry of branch) {
      const e = entry as {
        type?: string;
        customType?: string;
        details?: { components?: Array<{ type: string; props: Record<string, unknown> }>; handlerSubKey?: string; __pidroidExt?: string };
      };
      if (e.type !== "custom_message" || e.customType !== "a2ui") continue;
      if (e.details?.__pidroidExt !== "sample-checklist") continue;
      const subKey = e.details?.handlerSubKey;
      const comps = e.details?.components;
      if (!subKey || !Array.isArray(comps)) continue;
      // Rehydrate items from the persisted CheckBox components.
      const items: ChecklistItem[] = [];
      for (const c of comps) {
        if (c.type !== "CheckBox") continue;
        const ctx2 = (c.props["action"] as { context?: { itemId?: number } } | undefined)?.context;
        const itemId = ctx2?.itemId;
        if (itemId === undefined) continue;
        items.push({ id: itemId, text: String(c.props["label"] ?? ""), done: Boolean(c.props["value"]) });
      }
      lists.set(subKey, items);
    }
  };

  piX.on("session_start", async (_event, ctx) => reconstruct(ctx));
  piX.on("session_tree", async (_event, ctx) => reconstruct(ctx));

  piX.onCustomEntryAction((event) => {
    if (event.action !== "toggle") return;
    const items = lists.get(event.subKey);
    if (!items) return;
    const itemId = (event.payload as { itemId?: number })?.itemId;
    if (itemId === undefined) return;
    const item = items.find((i) => i.id === itemId);
    if (!item) return;
    item.done = !item.done;
    emit(event.subKey);
  });

  piX.registerCommand("checklist", {
    description: "Create an interactive A2UI checklist from a comma-separated list",
    handler: async (args: unknown, _ctx: ExtensionContext) => {
      const argString = typeof args === "string" ? args : "";
      const texts = argString.split(",").map((s) => s.trim()).filter((s) => s.length > 0);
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

> Note: the `.ts` source imports `PIDROID_CATALOG_ID` for readability, but the **runtime-executed** copy is the inline JS bundle in `worker.ts`, which must hardcode the URN string `"urn:pidroid:catalog:v1"` (the bundle has no module resolution). Keep the two in sync; the JS bundle's catalog id is a plain string literal.

- [ ] **Step 2: Update the inline JS bundle in worker.ts**

Replace the `sampleChecklistJsBundle` array in `src/agent/worker.ts` (lines ~695-756) with the CommonJS equivalent of the rewritten extension. It must: build the same descriptor (hardcoding `catalogId: "urn:pidroid:catalog:v1"`), call `pi.sendMessage({ customType: "a2ui", content, display: true, details })`, reconstruct from `custom_message` entries of customType `"a2ui"`, and route `onCustomEntryAction` toggles. Mirror the `.ts` logic line-for-line in ES5-compatible function form (as the existing bundle does).

- [ ] **Step 3: Run the unit suite**

Run: `npm test`
Expected: PASS (existing tests; the renamed customType must not break any unit test that asserted on `"checklist"` — update any such test to `"a2ui"`, or to the A2UI descriptor shape).

- [ ] **Step 4: Run the e2e acceptance test from Task 5**

Run: `npm run test:e2e -- tests/e2e/a2ui-checklist.spec.ts`
Expected: PASS — the full `/checklist` → A2UI render → toggle round-trip works.

- [ ] **Step 5: Commit**

```bash
git add src/extensions-default/sample-checklist.ts src/agent/worker.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): port sample-checklist to emit A2UI surfaces

The extension builds an A2uiSurfaceDescriptor (customType "a2ui") instead of
the checklist-specific payload; toggles round-trip via onCustomEntryAction.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 7: Reload persistence journey test

**Why:** the design's persistence claim is "the sendMessage anchor survives reload and the renderer re-draws it from history." This is a worker-restart / cross-remount gap — exactly the bug shape AGENTS.md flags as needing a journey test. The anchor is replayed by `messagesFromHistory` (role `"custom"`, customType `"a2ui"`, `details` = descriptor); the registry renders it the same as a live event. No code change is expected — if the test fails, the fix belongs in this task.

**Files:**
- Test: `tests/e2e/a2ui-checklist-journey.spec.ts`

- [ ] **Step 1: Write the reload journey test**

Create `tests/e2e/a2ui-checklist-journey.spec.ts`:

```ts
import { test, expect } from "@playwright/test";
import { bootApp } from "./fixtures/boot"; // match the project's existing helper

test("a2ui checklist survives reload and stays interactive", async ({ page }) => {
  await bootApp(page);
  await page.getByRole("textbox").fill("/checklist milk, eggs");
  await page.getByRole("textbox").press("Enter");

  const boxes = () => page.locator(".msg-a2ui").last().getByRole("checkbox");
  await expect(boxes()).toHaveCount(2);
  await boxes().first().click();
  await expect(boxes().first()).toBeChecked();

  // Reload — history replays the persisted A2UI anchor.
  await page.reload();
  await bootApp(page, { resume: true }); // resume the existing session per the harness

  const reloaded = page.locator(".msg-a2ui").last().getByRole("checkbox");
  await expect(reloaded).toHaveCount(2);
  await expect(reloaded.first()).toBeChecked(); // toggled state persisted
  // Still interactive after reload.
  await reloaded.nth(1).click();
  await expect(reloaded.nth(1)).toBeChecked();
});
```

> Match `bootApp`/resume semantics to the project's actual e2e fixtures. If a session-resume helper does not exist, drive a reload that lands on the same session via the Sessions tab, mirroring an existing reload journey spec.

- [ ] **Step 2: Run the journey test**

Run: `npm run test:e2e -- tests/e2e/a2ui-checklist-journey.spec.ts`
Expected: PASS. If the reloaded surface is not interactive, verify `messagesFromHistory` maps the `"a2ui"` custom message's `details` into `ChatEntry.data` (it already maps `msg["details"]` for role `"custom"`), and that `__pidroidExt` is present in the persisted `details` (it is — `wrapPiForExtension` injected it at emit time, and it is written to JSONL).

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/a2ui-checklist-journey.spec.ts
git commit -m "$(cat <<'EOF'
test(a2ui): reload journey proves A2UI anchor persists and stays interactive

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 8: Android verification (mandatory — worker-side change)

**Why:** Task 6 modified `src/agent/worker.ts` (the inline extension bundle). AGENTS.md requires `npm run test:android:bash` for any `src/agent/**` change; JSPI/WASM/MessagePort/real-Tauri-IPC only fully exercise on a real Android WebView. The A2UI renderer also runs in the Android WebView, so confirm the surface renders there too.

**Files:**
- Test: `tests/android/a2ui-checklist.spec.ts`

- [ ] **Step 1: Confirm an emulator is running**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
Expected: one device listed. If empty, start one: `emulator -list-avds` → `emulator -avd <name> -no-snapshot-load &` → `adb wait-for-device`. If you genuinely cannot, REPORT BLOCKED — do not skip.

- [ ] **Step 2: Write the Android render spec**

Create `tests/android/a2ui-checklist.spec.ts` following the conventions of the existing `tests/android/*.spec.ts` (device lifecycle, CDP attach, `PIDROID_E2E=1`). Assert that after `/checklist a, b` the `.msg-a2ui` surface renders two checkboxes and that a tap toggles the first. Mirror the structure of the nearest existing Android UI spec rather than inventing harness code.

- [ ] **Step 3: Run the Android bash subset + the new spec**

Run: `npm run test:android:bash`
Expected: PASS (~90 s) — confirms the modified worker bundle boots and the extension loads on a real WebView.

Then run the full Android suite to exercise the new UI spec:
Run: `npm run test:android`
Expected: PASS (~5 min), including `a2ui-checklist.spec.ts`.

- [ ] **Step 4: Commit**

```bash
git add tests/android/a2ui-checklist.spec.ts
git commit -m "$(cat <<'EOF'
test(a2ui): Android emulator spec for A2UI checklist render + toggle

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 9: Remove the dead checklist path

**Why:** the old hardcoded `<Checklist>` renderer and its `"checklist"` customType are now superseded by the generic A2UI path. Removing them (rather than leaving a compatibility shim) keeps the codebase honest — AGENTS.md: no backwards-compat shims when you can just change the code. Do this only after Tasks 1–8 are green.

**Files:**
- Delete: `src/ui/renderers/Checklist.tsx`
- Modify: `src/ui/renderers/builtins.tsx` (drop the `"checklist"` registration + import)
- Modify/Delete: any unit test that targeted `Checklist.tsx` specifically.

- [ ] **Step 1: Grep for remaining references**

Run: `grep -rn "Checklist\|\"checklist\"" src tests` (via the Grep tool)
Expected: only the A2UI-era references remain (extension command name `"checklist"` is fine — that is the slash command, not the customType). Confirm nothing still imports `renderers/Checklist`.

- [ ] **Step 2: Remove the old renderer + registration**

Delete `src/ui/renderers/Checklist.tsx`. Edit `src/ui/renderers/builtins.tsx` to remove the `Checklist` import and the `registerMessageRenderer("checklist", …)` call, leaving only the `"a2ui"` registration.

- [ ] **Step 3: Delete or update orphaned tests**

Remove or rewrite any test that imported `Checklist.tsx`. Search results from Step 1 enumerate them.

- [ ] **Step 4: Full type-check + unit + e2e**

Run: `npm run build && npm test && npm run test:e2e`
Expected: all PASS. `noUnusedLocals`/`noUnusedParameters` will catch any dangling import.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "$(cat <<'EOF'
refactor(a2ui): remove superseded hardcoded checklist renderer

The generic A2UI surface renderer fully replaces the checklist-specific
<Checklist> component and its "checklist" customType.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

## Self-Review

**Spec coverage:**
- Two-vocabularies (Component vs Widget) → Tasks 3-4 (Widget/builders) + Task 5 (renderer Components). ✓
- `urn:pidroid:catalog:v1` URN, basicCatalog subset, ProgressBar deferred → Task 2 (Text/Row/Column/Button/CheckBox only; ProgressBar is explicitly out of the skeleton). ✓
- Adopt `@a2ui/react`+`@a2ui/web_core` `/v0_9`, React 19 → Task 1. ✓
- Surfaces ⊥ session history; persistence via `sendMessage` anchor → Architecture note + Task 7. ✓
- Interactivity via action → `sendCustomEntryAction` → `dispatchCustomEntryAction` → Widget → new snapshot → Tasks 4-6. ✓
- `handlerSubKey` present ⇒ interactive, absent ⇒ display-only → `descriptor.handlerSubKey` gate in Task 5. ✓
- L1/L2/L3 labels never in code → the three layers map to real names (`Surface`/`render`/`Widget`); no `L1` identifiers. ✓
- Three-layer test policy + journey test → unit (1-4), Playwright (5,7), Android (8), journey (7). ✓

**Deferred (out of skeleton, follow-on plans):** transient surface-op Pi RPC channel; `ctx.ui` slot/overlay placement; ProgressBar + full catalog; `updateDataModel` data-binding; widget library packaging (`@pidroid/widgets`); in-place `update_custom_message`; framework `reconstructFromHistory` helper.

**Placeholder scan:** the only deliberately-deferred concrete shapes are the `@a2ui/*` `/v0_9` call/field names, which Task 1 verifies against the installed `.d.ts` and a live render before any dependent task runs. All PiDroid-side code is complete. No "TBD"/"add error handling"/"similar to Task N".

**Type consistency:** `A2uiSurfaceDescriptor` / `ComponentNode` (descriptor.ts) are the single shared shape; `Surface.updateComponents(components, root)`, `render(surface, tree)`, `Widget.action(event, context)`, and `ChecklistWidget.action`/`renderNow`/`contentString` are referenced identically across Tasks 3-6. The renderer reads `descriptor.handlerSubKey`/`__pidroidExt`/`surfaceId` exactly as the worker writes them.

---

## Execution Handoff

Plan complete and saved to `docs/superpowers/plans/2026-05-30-extension-ui-a2ui-walking-skeleton.md`. Two execution options:

1. **Subagent-Driven (recommended)** — fresh subagent per task, two-stage review between tasks, fast iteration.
2. **Inline Execution** — execute tasks in this session with checkpoints for review.

Which approach?
