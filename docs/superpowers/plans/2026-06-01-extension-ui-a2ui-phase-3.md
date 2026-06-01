# A2UI Extension UI — Phase 3 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **⚠️ Prerequisite: Phases 1 and 2 must be merged.** This plan assumes all files from the Phase 1 and Phase 2 plans are present: `src/ui/a2ui/`, `src/agent/widgets/`, `src/ui/renderers/A2uiSurfaceContainer.tsx`, `src/ui/a2ui/catalog.tsx` with 9 types, etc. If either phase has not landed, **STOP and report blocked.**

**Goal:** Add `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, and `Slider` to `urn:pidroid:catalog:v1` with `autoCommit` support — renderer fires a `"$autoCommit"` action to the worker whenever a bound input value changes locally, enabling form-style UI without a `Button` per change.

**Architecture:** Three complementary additions inside the Phase 1+2 seams. (1) **Wire + Surface API** (`protocol.ts`, `wire.ts`, `surface.ts`, `surface-store.ts`): extend `createSurface` to carry `autoCommit?: boolean`; `Surface.create()` accepts an options object; `SurfaceStore` tracks the flag per surface. (2) **Catalog + renderer** (`catalog.tsx`, `A2uiSurfaceContainer.tsx`): pull five new input types from `basicCatalog`; add a `useEffect` in the container that subscribes to `MessageProcessor`'s local-model-change hook and fires `"$autoCommit"` actions back to the worker. (3) **Worker-side** (`tree.ts`, `form-widget.ts`, `sample-form.ts`): five new tree builders, a `FormWidget` that handles `"$autoCommit"` in `onAction()` by calling `surface.setData()`, and a `/form` command as the end-to-end proof. A cuttable ninth task migrates the checklist from Button-rows to native `CheckBox` + `autoCommit`.

**Tech Stack:** Identical to Phase 2 (TypeScript strict, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters`, React 19, `@a2ui/react@^0.10.0` + `@a2ui/web_core@^0.10.0`, vitest node env, Playwright, Android emulator). No new packages.

**Spec reference:** `docs/superpowers/specs/2026-05-30-extension-ui-a2ui-design.md` §2–3 (inputs, autoCommit); `docs/superpowers/specs/2026-06-01-extension-ui-a2ui-phase-3-design.md` (decisions pinned during brainstorming).

---

## Success Criteria (Definition of Done)

Phase 3 is complete when **every** box below is checkable.

**Functional**
- [ ] **SC1 — Catalog extended.** `PIDROID_CATALOG_TYPES.length === 14`. **Falsify:** catalog unit test asserts this.
- [ ] **SC2 — CheckBox autoCommit.** Toggling a `CheckBox` on an `autoCommit` surface causes the worker to call `surface.setData("/active", <bool>)`, producing an `updateDataModel` op — without any `Button` click. **Falsify:** E2E captures `updateDataModel` for `/active` after checkbox interaction.
- [ ] **SC3 — TextField autoCommit.** Typing in a `TextField` causes `surface.setData("/name", <string>)` on the worker side. **Falsify:** E2E captures `updateDataModel` for `/name`.
- [ ] **SC4 — ChoicePicker autoCommit.** Selecting a `ChoicePicker` option causes `surface.setData("/priority", <string>)`. **Falsify:** E2E captures `updateDataModel` for `/priority`.
- [ ] **SC5 — Slider autoCommit.** Moving a `Slider` causes `surface.setData("/weight", <number>)`. **Falsify:** E2E captures `updateDataModel` for `/weight`.
- [ ] **SC6 — DateTimeInput cataloged.** `pidroidCatalog.components.get("DateTimeInput")` is non-null. **Falsify:** catalog unit test. (Interactive E2E deferred — picker UI is browser-platform-specific.)
- [ ] **SC7 — Submit collects snapshot.** Clicking the Submit button in the form surface calls `onSubmit(snapshot)` with the current values of all fields. **Falsify:** unit test on `FormWidget.onAction("submit")`.

**Structural**
- [ ] **SC8 — Phase 1+2 regression-free.** All Phase 1+2 unit tests pass. Only `tree.ts`, `catalog.tsx`, `surface.ts`, `wire.ts`, `protocol.ts`, `surface-store.ts`, and `A2uiSurfaceContainer.tsx` are modified; none of their existing tests change meaning.

**Quality gates**
- [ ] **SC9 — Unit:** `npm test` PASS (new tests: `a2ui-surface-options`, `a2ui-catalog-phase3`, `a2ui-tree-phase3`, `a2ui-form-widget`).
- [ ] **SC10 — Build/type:** `npm run build` PASS — `tsc --noEmit` clean, no unused locals/params in new files.
- [ ] **SC11 — E2E:** `npm run test:e2e -- a2ui-phase3` PASS.
- [ ] **SC12 — Android:** `npm run test:android:bash` and `npm run test:android` PASS.

**Cuttable (Task 9 only)**
- [ ] **SC13 — Checklist migration.** `/checklist` uses native `CheckBox` per row; toggling persists without a `Button` click. All Phase 1 checklist tests updated.

**Explicit non-goals (do NOT ship in Phase 3)**
- `Checkable.checks` / `VALIDATION_FAILED` → Phase 4.
- Catalog functions → Phase 5.
- Out-of-chat slots / overlays → Phase 6.
- `@pidroid/widgets` package → Phase 7.

---

## File Structure

**New files:**
- `src/agent/widgets/form-widget.ts` — `FormWidget`: Card/Column/inputs surface; handles `$autoCommit` and `submit`.
- `src/extensions-default/sample-form.ts` — factory for `"form"` renderer + `/form` command.
- `tests/a2ui-surface-options.test.ts` — unit tests for `Surface.create()` options + `SurfaceStore.getAutoCommit()`.
- `tests/a2ui-catalog-phase3.test.tsx` — catalog membership + `basicCatalog` presence for the five new types.
- `tests/a2ui-tree-phase3.test.ts` — tree builder unit tests for `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, `Slider`.
- `tests/a2ui-form-widget.test.ts` — `FormWidget` unit tests (render, `$autoCommit`, submit).
- `tests/e2e/a2ui-phase3.spec.ts` — Playwright tests for autoCommit round-trips and form submit.
- `tests/android/a2ui-phase3.spec.ts` — Android emulator mirror.

**Modified files:**
- `src/ui/a2ui/protocol.ts` — add `autoCommit?: boolean` to `A2uiWireMessage.createSurface`.
- `src/ui/a2ui/wire.ts` — extend `createSurfaceMsg` to accept `options`.
- `src/agent/widgets/surface.ts` — add `options?: { autoCommit?: boolean }` to `create()`.
- `src/ui/a2ui/surface-store.ts` — add `getAutoCommit(surfaceId)` method.
- `src/ui/renderers/A2uiSurfaceContainer.tsx` — add autoCommit `useEffect` that fires `"$autoCommit"` actions.
- `src/ui/a2ui/catalog.tsx` — extend `PIDROID_CATALOG_TYPES` to 14; pull five new types from `basicCatalog`.
- `src/agent/widgets/tree.ts` — add `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, `Slider` builders + `ChoiceOption` type.
- `src/agent/extension-host.ts` — add five builders to `wrapped["ui"]`.
- `src/agent/worker.ts` — import + register `sampleFormFactory`.
- `src/ui/renderers/builtins.tsx` — register `"form"` renderer.

**Unchanged:** `src/pi-rpc/types.ts`, `src/agent/widgets/surface-runtime.ts`, `src/agent/widgets/widget.ts`, `src/agent/widgets/checklist/`, `src/ui/a2ui/components/ProgressBar.tsx`.

**Cuttable (Task 9 only):**
- `src/agent/widgets/checklist/widget.ts` — migrate to `CheckBox` + `autoCommit`.

---

### Task 1: De-risking — verify MessageProcessor subscription API and input prop shapes

**Why first:** The autoCommit renderer mechanism (Task 3) depends entirely on whether `@a2ui/web_core`'s `MessageProcessor` exposes a local-model-change subscription hook. Task 3 is written for the expected (hook exists) path; this task confirms the API before a line of renderer code is written. A wrong assumption here cascades through every step in Task 3.

**Files:** none (read-only investigation).

- [ ] **Step 1: Find the MessageProcessor subscription API**

```bash
# Locate the MessageProcessor class definition:
find node_modules/@a2ui/web_core/dist/v0_9 -name "*.d.ts" | sort
cat node_modules/@a2ui/web_core/dist/v0_9/index.d.ts | grep -A 30 "class MessageProcessor"
```

Look for a method that fires when an input component writes to the local data model. Common names: `subscribeToLocalChanges`, `onLocalModelChange`, `subscribeLocal`, `addLocalChangeListener`, `onDataChange`. Record:
- Exact method name on `MessageProcessor` (or `processor.model`)
- Callback signature: `(path: string, value: unknown, sourceComponentId?: string) => void` or similar
- Return type: unsubscribe function, or something else

If **no such method exists**: write `STOP — Path C unavailable` in the Task 1 findings and consult with the user before proceeding to Task 3. Do not attempt Task 3 without the hook.

- [ ] **Step 2: Verify createSurface schema allows extra fields**

```bash
# Look for the Zod schema used by MessageProcessor for createSurface:
grep -r "createSurface\|unevaluatedProperties" node_modules/@a2ui/web_core/dist/v0_9/ --include="*.js" | grep -i "zod\|schema\|unevaluated" | head -20
```

Check whether `createSurface`'s Zod schema has `unevaluatedProperties: false` (which would reject our `autoCommit` field). If it does, Task 2 uses the Pi RPC envelope fallback described at the bottom of the Task 2 findings template. Record: **strict (fallback needed)** or **permissive (primary path)**.

- [ ] **Step 3: Read input component prop shapes from @a2ui type definitions**

```bash
cat node_modules/@a2ui/react/dist/v0_9/index.d.ts | grep -A 10 "CheckBox\|TextField\|ChoicePicker\|DateTimeInput\|Slider"
```

Record exact prop names and types for each of the five components. Pay special attention to:
- `CheckBox`: is the label prop `label` or something else? Is the value `boolean`?
- `ChoicePicker`: what is the `options` element shape? Does it use `label`/`value`, `id`/`text`, or something else?
- `Slider`: prop names for min/max/step?
- `DateTimeInput`: what are the date/time enable props called?
- `TextField`: `variant` values exact strings?

- [ ] **Step 4: Confirm how A2uiSurfaceContainer dispatches actions**

```bash
cat src/ui/renderers/A2uiSurfaceContainer.tsx
```

Confirm: the action handler passed to `new MessageProcessor(...)` calls `client.sendSurfaceAction(action)`. Record the exact call form so Task 3 reuses the same path. Also confirm: `getRpcClientForRenderers()` is the function used to get the client.

- [ ] **Step 5: Record all findings**

Append the following block to the bottom of this file and fill in every field before proceeding to Task 2:

```
## Task 1 Findings

- MessageProcessor local-change hook: <exact method name, e.g. subscribeToLocalChanges | NONE>
- Hook lives on: <processor directly | processor.model | other>
- Callback signature: <(path: string, value: unknown, sourceComponentId: string) => void | other>
- Returns unsubscribe: <yes | no — if no, record cleanup mechanism>
- createSurface schema: <permissive (primary path) | strict (use Pi RPC fallback)>
- CheckBox props: <label: string, value: boolean | other>
- TextField props: <value: string, label?: string, variant?: "shortText"|"longText"|"number"|"obscured" | corrections>
- ChoicePicker option shape: <{ label: string, value: string } | corrections>
- ChoicePicker value type: <string (mutuallyExclusive) | string[] (multipleSelection) | corrections>
- DateTimeInput props: <value: string, enableDate?: boolean, enableTime?: boolean | corrections>
- Slider props: <value: number, min?: number, max?: number, step?: number | corrections>
- Action dispatch in container: <confirm getRpcClientForRenderers().sendSurfaceAction(action) | corrections>
- Path C available: <yes — proceed to Task 3 as written | no — STOP>
```

---

### Task 2: autoCommit wire + Surface API

**Files:**
- Modify: `src/ui/a2ui/protocol.ts`
- Modify: `src/ui/a2ui/wire.ts`
- Modify: `src/agent/widgets/surface.ts`
- Modify: `src/ui/a2ui/surface-store.ts`
- Create: `tests/a2ui-surface-options.test.ts`

> **If Task 1 found `createSurface` schema is strict:** use the Pi RPC envelope fallback instead. See the note at the bottom of this task for the three-line change to `src/pi-rpc/types.ts` and the corresponding `SurfaceStore` adjustment.

- [ ] **Step 1: Write the failing tests**

Create `tests/a2ui-surface-options.test.ts`:

```typescript
import { describe, it, expect } from "vitest";
import { Surface } from "../src/agent/widgets/surface";
import { Text } from "../src/agent/widgets/tree";
import { SurfaceStore } from "../src/ui/a2ui/surface-store";
import { PIDROID_CATALOG_ID } from "../src/ui/a2ui/protocol";
import type { A2uiWireMessage } from "../src/ui/a2ui/protocol";
import type { PiRpcEvent } from "../src/pi-rpc/types";

describe("Surface.create() autoCommit option", () => {
  function makeSurface() {
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    return { surface, ops };
  }

  it("without options: createSurface has no autoCommit field", () => {
    const { surface, ops } = makeSurface();
    surface.create(Text("hello"), {});
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.autoCommit).toBeUndefined();
  });

  it("with { autoCommit: true }: createSurface includes autoCommit: true", () => {
    const { surface, ops } = makeSurface();
    surface.create(Text("hello"), {}, { autoCommit: true });
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.autoCommit).toBe(true);
  });

  it("with { autoCommit: false }: autoCommit field is omitted (wire stays compact)", () => {
    const { surface, ops } = makeSurface();
    surface.create(Text("hello"), {}, { autoCommit: false });
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.autoCommit).toBeUndefined();
  });

  it("other create() behavior is unchanged: emits createSurface + updateComponents + updateDataModel", () => {
    const { surface, ops } = makeSurface();
    surface.create(Text("hello"), { "/x": 1 }, { autoCommit: true });
    const opKeys = ops.map(
      (m) => Object.keys(m).filter((k) => k !== "version")[0],
    );
    expect(opKeys).toEqual(["createSurface", "updateComponents", "updateDataModel"]);
  });
});

describe("SurfaceStore.getAutoCommit()", () => {
  function makeStore() {
    const store = new SurfaceStore();
    let callback: ((event: PiRpcEvent) => void) = () => {};
    store.attach({ subscribe: (cb) => { callback = cb; return () => {}; } });
    return { store, push: (msg: A2uiWireMessage) => callback({ type: "surface_op", surfaceId: "s1", message: msg }) };
  }

  it("returns false for unknown surface", () => {
    const { store } = makeStore();
    expect(store.getAutoCommit("unknown")).toBe(false);
  });

  it("returns false when createSurface has no autoCommit field", () => {
    const { store, push } = makeStore();
    push({ version: "v0.9", createSurface: { surfaceId: "s1", catalogId: PIDROID_CATALOG_ID } });
    expect(store.getAutoCommit("s1")).toBe(false);
  });

  it("returns true when createSurface has autoCommit: true", () => {
    const { store, push } = makeStore();
    push({ version: "v0.9", createSurface: { surfaceId: "s1", catalogId: PIDROID_CATALOG_ID, autoCommit: true } });
    expect(store.getAutoCommit("s1")).toBe(true);
  });
});
```

- [ ] **Step 2: Run to verify they fail**

```bash
npx vitest run tests/a2ui-surface-options.test.ts
```

Expected: FAIL — TypeScript errors on `{ autoCommit: true }` argument and `getAutoCommit` not found. This is correct.

- [ ] **Step 3: Extend the A2UI wire message type**

Edit `src/ui/a2ui/protocol.ts`. Change the `createSurface` field:

```typescript
export interface A2uiWireMessage {
  version: typeof A2UI_VERSION;
  createSurface?: {
    surfaceId: string;
    catalogId: string;
    autoCommit?: boolean; // Phase 3: PiDroid autoCommit flag — renderer fires "$autoCommit" actions on local input changes
  };
  updateComponents?: { surfaceId: string; components: ComponentNode[] };
  updateDataModel?: { surfaceId: string; path?: string; value?: unknown };
  deleteSurface?: { surfaceId: string };
}
```

- [ ] **Step 4: Extend the createSurfaceMsg builder**

Edit `src/ui/a2ui/wire.ts`. Replace the existing `createSurfaceMsg`:

```typescript
export function createSurfaceMsg(
  surfaceId: string,
  catalogId: string,
  options?: { autoCommit?: boolean },
): A2uiWireMessage {
  return {
    version: A2UI_VERSION,
    createSurface: {
      surfaceId,
      catalogId,
      ...(options?.autoCommit ? { autoCommit: true } : {}),
    },
  };
}
```

- [ ] **Step 5: Extend Surface.create()**

Edit `src/agent/widgets/surface.ts`. Change the `create` method signature and body:

```typescript
create(
  rootBuilder: TreeNode,
  initialData: Record<string, unknown>,
  options?: { autoCommit?: boolean },
): void {
  this.components = flatten(rootBuilder);
  this.data = { ...initialData };
  this.emit(createSurfaceMsg(this.surfaceId, PIDROID_CATALOG_ID, options));
  this.emit(updateComponentsMsg(this.surfaceId, this.components));
  for (const [path, value] of Object.entries(this.data)) {
    this.emit(updateDataModelMsg(this.surfaceId, path, value));
  }
}
```

- [ ] **Step 6: Add SurfaceStore.getAutoCommit()**

Edit `src/ui/a2ui/surface-store.ts`. Add this method to the `SurfaceStore` class, after `getAllMessages()`:

```typescript
getAutoCommit(surfaceId: string): boolean {
  const messages = this.surfaces.get(surfaceId)?.messages ?? [];
  const csMsg = messages.find((m) => m.createSurface !== undefined);
  return csMsg?.createSurface?.autoCommit === true;
}
```

- [ ] **Step 7: Run the tests to verify they pass**

```bash
npx vitest run tests/a2ui-surface-options.test.ts
```

Expected: PASS — all six tests green.

- [ ] **Step 8: Run the full unit suite (regression check)**

```bash
npm test
```

Expected: PASS — Phase 1+2 tests unaffected.

- [ ] **Step 9: Commit**

```bash
git add src/ui/a2ui/protocol.ts src/ui/a2ui/wire.ts src/agent/widgets/surface.ts \
        src/ui/a2ui/surface-store.ts tests/a2ui-surface-options.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): autoCommit wire — Surface.create() options + SurfaceStore.getAutoCommit()

Extends createSurface A2UI message with autoCommit?: boolean. Surface.create()
accepts { autoCommit?: boolean } options; SurfaceStore.getAutoCommit(surfaceId)
reads the flag for the renderer to enable the $autoCommit action hook.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

> **Pi RPC envelope fallback** (only if Task 1 found `createSurface` schema is strict):
> Instead of Steps 3–4 above, add `pidroidOptions?: { autoCommit?: boolean }` to the `surface_op` union in `src/pi-rpc/types.ts`. Then in `Surface.ts`, change `EmitSink` to `(message: A2uiWireMessage, pidroidOptions?: { autoCommit?: boolean }) => void` and thread `options` through `emit(createSurfaceMsg(...), options)`. Update `SurfaceStore.attach()` to read `pidroidOptions?.autoCommit` from the raw `PiRpcEvent`. This is a 3-file change that bypasses the A2UI schema entirely.

---

### Task 3: autoCommit renderer mechanism

**Files:**
- Modify: `src/ui/renderers/A2uiSurfaceContainer.tsx`

> **Read Task 1 findings before this task.** The method name and callback signature in Step 3 come from Task 1. Every `// ← Task 1` marker below must be reconciled with the recorded findings before the step runs.

- [ ] **Step 1: Read A2uiSurfaceContainer.tsx to understand current structure**

```bash
cat src/ui/renderers/A2uiSurfaceContainer.tsx
```

Identify: (a) where the `processor` is created via `useMemo`, (b) the `version` sync store, (c) the `surface` memo, and (d) the `getRpcClientForRenderers()` action dispatch. The autoCommit `useEffect` will be inserted after the `surface` memo.

- [ ] **Step 2: Add the autoCommit import**

At the top of `A2uiSurfaceContainer.tsx`, add `useEffect` to the React import if it is not already imported:

```typescript
import { useMemo, useRef, useSyncExternalStore, useEffect } from "react";
```

Also add the `surfaceStore` import if it is not already present (it should already be there from Phase 1):
```typescript
import { surfaceStore } from "../a2ui/surface-store";
```

- [ ] **Step 3: Add the autoCommit hook**

Inside `A2uiSurfaceContainer`, after the `surface` `useMemo` block and before the `if (!surface) return null;` guard, add:

```typescript
// autoCommit: when the surface was created with { autoCommit: true }, subscribe to local
// model changes in the MessageProcessor and re-fire them as "$autoCommit" worker actions.
const autoCommit = surfaceStore.getAutoCommit(surfaceId);

useEffect(() => {
  if (!autoCommit) return undefined;

  // ← Task 1: replace "subscribeToLocalChanges" with the confirmed method name.
  //   Replace the callback parameter names/types to match the confirmed signature.
  //   If the method lives on processor.model rather than processor directly, adjust accordingly.
  //   If no such method exists (Task 1 said STOP), do not proceed — file a blocker.
  type LocalChangeCb = (path: string, value: unknown, sourceComponentId: string) => void;
  type SubscribeFn = (cb: LocalChangeCb) => () => void;

  const model = processor.model as Record<string, unknown>;
  const subscribeFn = model["subscribeToLocalChanges"] as SubscribeFn | undefined; // ← method name from Task 1
  if (!subscribeFn) {
    console.error(
      "[a2ui] autoCommit: MessageProcessor exposes no local-change subscription hook. " +
        "See Task 1 fallback in the Phase 3 plan — Path C is unavailable.",
    );
    return undefined;
  }

  return subscribeFn((path, value, sourceComponentId) => {
    const client = getRpcClientForRenderers();
    if (!client) return;
    client.sendSurfaceAction({
      name: "$autoCommit",
      surfaceId,
      sourceComponentId: sourceComponentId ?? "unknown",
      timestamp: new Date().toISOString(),
      context: { path, value },
    });
  });
}, [autoCommit, surfaceId, processor]);
```

- [ ] **Step 4: Build check**

```bash
npm run build
```

Expected: PASS — `tsc --noEmit` clean. If there are type errors on the `subscribeFn` call, adjust the cast to match the confirmed signature from Task 1.

- [ ] **Step 5: Full unit suite (regression check)**

```bash
npm test
```

Expected: PASS. The autoCommit hook only runs in the browser (renderer), so the node-env unit suite is not affected by this change.

- [ ] **Step 6: Commit**

```bash
git add src/ui/renderers/A2uiSurfaceContainer.tsx
git commit -m "$(cat <<'EOF'
feat(a2ui): autoCommit renderer hook — fires \$autoCommit action on local input changes

When a surface was created with autoCommit:true, subscribes to MessageProcessor's
local-change hook and re-fires each change as a "\$autoCommit" worker action carrying
{ path, value }. Worker-side widgets handle it in onAction() by calling setData().

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 4: Extend the catalog to 14 types

**Files:**
- Modify: `src/ui/a2ui/catalog.tsx`
- Create: `tests/a2ui-catalog-phase3.test.tsx`

> **Read Task 1 findings before this task.** If any of the five type names differ from the ones listed below, correct them before running the tests.

- [ ] **Step 1: Write the failing catalog test**

Create `tests/a2ui-catalog-phase3.test.tsx`:

```typescript
import { describe, it, expect } from "vitest";
import { basicCatalog } from "@a2ui/react/v0_9";
import { pidroidCatalog, PIDROID_CATALOG_TYPES } from "../src/ui/a2ui/catalog";

describe("pidroidCatalog phase 3", () => {
  it("covers all 14 Phase 1+2+3 types (SC1)", () => {
    const expected = [
      // Phase 1
      "Text", "Row", "Column", "Button",
      // Phase 2
      "Card", "Image", "Icon", "Divider", "ProgressBar",
      // Phase 3
      "CheckBox", "TextField", "ChoicePicker", "DateTimeInput", "Slider",
    ];
    expect([...PIDROID_CATALOG_TYPES]).toEqual(expect.arrayContaining(expected));
    expect(PIDROID_CATALOG_TYPES.length).toBe(14); // SC1
  });

  it("all five Phase 3 types ARE in basicCatalog (would fail if @a2ui drifts)", () => {
    // ← If Task 1 found any of these names differ, update the array here.
    for (const type of ["CheckBox", "TextField", "ChoicePicker", "DateTimeInput", "Slider"] as const) {
      expect(basicCatalog.components.get(type)).toBeDefined();
    }
  });

  it("all 14 types resolve to a non-null implementation via pidroidCatalog", () => {
    for (const type of PIDROID_CATALOG_TYPES) {
      expect(pidroidCatalog.components.get(type)).toBeDefined();
    }
  });
});
```

- [ ] **Step 2: Run to verify it fails**

```bash
npx vitest run tests/a2ui-catalog-phase3.test.tsx
```

Expected: FAIL — `PIDROID_CATALOG_TYPES.length` is 9; the five new types are missing.

- [ ] **Step 3: Extend catalog.tsx**

Edit `src/ui/a2ui/catalog.tsx`. Replace the `PIDROID_CATALOG_TYPES` array and the `BASIC_CATALOG_TYPES` filter:

```typescript
export const PIDROID_CATALOG_TYPES = [
  "Text",
  "Row",
  "Column",
  "Button", // Phase 1
  "Card",
  "Image",
  "Icon",
  "Divider", // Phase 2 — adopted from basicCatalog
  "ProgressBar", // Phase 2 — PiDroid addition (custom React component)
  "CheckBox",
  "TextField",
  "ChoicePicker",
  "DateTimeInput",
  "Slider", // Phase 3 — adopted from basicCatalog
] as const;

export type PidroidCatalogType = (typeof PIDROID_CATALOG_TYPES)[number];

const BASIC_CATALOG_TYPES = PIDROID_CATALOG_TYPES.filter(
  (t): t is Exclude<PidroidCatalogType, "ProgressBar"> => t !== "ProgressBar",
);
```

The rest of `catalog.tsx` is unchanged — the existing `basicComponents` map and `progressBarImpl` registration already handle all types that aren't `ProgressBar`.

> **If Task 1 found any type name differs** (e.g., `"ChoicePicker"` is `"SelectPicker"`): update the name in `PIDROID_CATALOG_TYPES` above and in the test array in Step 1.

- [ ] **Step 4: Run the catalog tests to verify they pass**

```bash
npx vitest run tests/a2ui-catalog-phase3.test.tsx
```

Expected: PASS — all three tests green.

- [ ] **Step 5: Run the full unit suite (regression check)**

```bash
npm test
```

Expected: PASS. The Phase 2 catalog test (`tests/a2ui-catalog-phase2.test.tsx`) still asserts `length === 9` — update it to `14` now that Phase 3 has landed:

Open `tests/a2ui-catalog-phase2.test.tsx`. Find the line:
```typescript
expect(PIDROID_CATALOG_TYPES.length).toBe(expected.length);
```
The `expected` array there lists 9 items. Add the five Phase 3 types to it so the count stays correct:
```typescript
const expected = [
  "Text", "Row", "Column", "Button",
  "Card", "Image", "Icon", "Divider", "ProgressBar",
  "CheckBox", "TextField", "ChoicePicker", "DateTimeInput", "Slider",
];
expect([...PIDROID_CATALOG_TYPES]).toEqual(expect.arrayContaining(expected));
expect(PIDROID_CATALOG_TYPES.length).toBe(14);
```

Re-run `npm test` and verify PASS.

- [ ] **Step 6: Commit**

```bash
git add src/ui/a2ui/catalog.tsx tests/a2ui-catalog-phase3.test.tsx tests/a2ui-catalog-phase2.test.tsx
git commit -m "$(cat <<'EOF'
feat(a2ui): extend urn:pidroid:catalog:v1 to Phase 3 input components

Pull CheckBox/TextField/ChoicePicker/DateTimeInput/Slider from basicCatalog.
PIDROID_CATALOG_TYPES grows from 9 to 14 — full display + input catalog.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 5: Tree builders for Phase 3 input types

**Files:**
- Modify: `src/agent/widgets/tree.ts`
- Modify: `src/agent/extension-host.ts`
- Create: `tests/a2ui-tree-phase3.test.ts`

> **Read Task 1 findings before this task.** Correct prop names in the builder functions below if Task 1 recorded different names (e.g., `ChoicePicker` option shape or `Slider` min/max prop names).

- [ ] **Step 1: Write the failing tree tests**

Create `tests/a2ui-tree-phase3.test.ts`:

```typescript
import { describe, it, expect } from "vitest";
import {
  CheckBox,
  TextField,
  ChoicePicker,
  DateTimeInput,
  Slider,
  Column,
  bind,
  flatten,
} from "../src/agent/widgets/tree";

describe("Phase 3 tree builders", () => {
  describe("CheckBox", () => {
    it("flattens to { component: 'CheckBox', label, value }", () => {
      const nodes = flatten(CheckBox({ label: "Done", value: false }));
      expect(nodes[0].component).toBe("CheckBox");
      expect((nodes[0] as { label?: string }).label).toBe("Done");
      expect((nodes[0] as { value?: boolean }).value).toBe(false);
    });

    it("accepts DataBinding for value", () => {
      const nodes = flatten(CheckBox({ label: "Done", value: bind("/done") }));
      expect((nodes[0] as { value?: unknown }).value).toEqual({ path: "/done" });
    });

    it("accepts DataBinding for label", () => {
      const nodes = flatten(CheckBox({ label: bind("/labelText"), value: bind("/done") }));
      expect((nodes[0] as { label?: unknown }).label).toEqual({ path: "/labelText" });
    });
  });

  describe("TextField", () => {
    it("flattens to { component: 'TextField', value }", () => {
      const nodes = flatten(TextField({ value: "" }));
      expect(nodes[0].component).toBe("TextField");
    });

    it("includes optional props when provided", () => {
      const nodes = flatten(
        TextField({ value: bind("/name"), label: "Name", variant: "shortText", placeholder: "Enter name" }),
      );
      expect((nodes[0] as { label?: string }).label).toBe("Name");
      expect((nodes[0] as { variant?: string }).variant).toBe("shortText");
      expect((nodes[0] as { placeholder?: string }).placeholder).toBe("Enter name");
    });

    it("omits optional props when not provided", () => {
      const nodes = flatten(TextField({ value: "" }));
      expect((nodes[0] as { label?: unknown }).label).toBeUndefined();
      expect((nodes[0] as { variant?: unknown }).variant).toBeUndefined();
    });
  });

  describe("ChoicePicker", () => {
    const options = [
      { label: "Low", value: "low" },
      { label: "High", value: "high" },
    ];

    it("flattens to { component: 'ChoicePicker', options, value, variant }", () => {
      const nodes = flatten(
        ChoicePicker({ options, value: "low", variant: "mutuallyExclusive" }),
      );
      expect(nodes[0].component).toBe("ChoicePicker");
      expect((nodes[0] as { variant?: string }).variant).toBe("mutuallyExclusive");
      expect((nodes[0] as { options?: unknown }).options).toEqual(options);
    });

    it("accepts DataBinding for value", () => {
      const nodes = flatten(
        ChoicePicker({ options, value: bind("/priority"), variant: "mutuallyExclusive" }),
      );
      expect((nodes[0] as { value?: unknown }).value).toEqual({ path: "/priority" });
    });

    it("accepts multipleSelection variant", () => {
      const nodes = flatten(
        ChoicePicker({ options, value: bind("/tags"), variant: "multipleSelection" }),
      );
      expect((nodes[0] as { variant?: string }).variant).toBe("multipleSelection");
    });
  });

  describe("DateTimeInput", () => {
    it("flattens to { component: 'DateTimeInput', value }", () => {
      const nodes = flatten(DateTimeInput({ value: "2026-06-01T00:00:00Z" }));
      expect(nodes[0].component).toBe("DateTimeInput");
      expect((nodes[0] as { value?: string }).value).toBe("2026-06-01T00:00:00Z");
    });

    it("accepts DataBinding for value", () => {
      const nodes = flatten(DateTimeInput({ value: bind("/date") }));
      expect((nodes[0] as { value?: unknown }).value).toEqual({ path: "/date" });
    });

    it("includes enableDate and enableTime when provided", () => {
      const nodes = flatten(DateTimeInput({ value: bind("/date"), enableDate: true, enableTime: false }));
      expect((nodes[0] as { enableDate?: boolean }).enableDate).toBe(true);
      expect((nodes[0] as { enableTime?: boolean }).enableTime).toBe(false);
    });

    it("omits enableDate/enableTime when not provided", () => {
      const nodes = flatten(DateTimeInput({ value: "" }));
      expect((nodes[0] as { enableDate?: unknown }).enableDate).toBeUndefined();
    });
  });

  describe("Slider", () => {
    it("flattens to { component: 'Slider', value }", () => {
      const nodes = flatten(Slider({ value: 50 }));
      expect(nodes[0].component).toBe("Slider");
      expect((nodes[0] as { value?: number }).value).toBe(50);
    });

    it("accepts DataBinding for value", () => {
      const nodes = flatten(Slider({ value: bind("/weight") }));
      expect((nodes[0] as { value?: unknown }).value).toEqual({ path: "/weight" });
    });

    it("includes min, max, step when provided", () => {
      const nodes = flatten(Slider({ value: 50, min: 0, max: 100, step: 5 }));
      expect((nodes[0] as { min?: number }).min).toBe(0);
      expect((nodes[0] as { max?: number }).max).toBe(100);
      expect((nodes[0] as { step?: number }).step).toBe(5);
    });

    it("omits min/max/step when not provided", () => {
      const nodes = flatten(Slider({ value: 50 }));
      expect((nodes[0] as { min?: unknown }).min).toBeUndefined();
    });
  });

  describe("composition: Column of mixed inputs", () => {
    it("produces a flat list with 'root' as the Column node", () => {
      const options = [{ label: "A", value: "a" }];
      const nodes = flatten(
        Column({
          children: [
            TextField({ value: bind("/name") }),
            CheckBox({ label: "Active", value: bind("/active") }),
            ChoicePicker({ options, value: bind("/choice"), variant: "mutuallyExclusive" }),
            Slider({ value: bind("/weight"), min: 0, max: 100 }),
          ],
        }),
      );
      expect(nodes.find((n) => n.id === "root")?.component).toBe("Column");
      expect(nodes.some((n) => n.component === "TextField")).toBe(true);
      expect(nodes.some((n) => n.component === "CheckBox")).toBe(true);
      expect(nodes.some((n) => n.component === "ChoicePicker")).toBe(true);
      expect(nodes.some((n) => n.component === "Slider")).toBe(true);
    });
  });
});
```

- [ ] **Step 2: Run to verify it fails**

```bash
npx vitest run tests/a2ui-tree-phase3.test.ts
```

Expected: FAIL — `CheckBox`, `TextField`, etc. not exported from `tree.ts`.

- [ ] **Step 3: Add the ChoiceOption type and five builder functions to tree.ts**

Open `src/agent/widgets/tree.ts`. Append the following after the Phase 2 builder functions (after `ProgressBar`):

```typescript
// ─── Phase 3 interactive input additions ──────────────────────────────────────

/**
 * CheckBox: A single labelled boolean toggle. Bound `value` is written to the
 * client data model locally; if the surface has autoCommit:true, the renderer
 * fires a "$autoCommit" action to the worker.
 * ← If Task 1 found a different prop name for label or value, update here.
 */
export function CheckBox(opts: {
  label: string | DataBinding;
  value: boolean | DataBinding;
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "CheckBox",
    props: {
      label: opts.label,
      value: opts.value,
      ...(opts.props ?? {}),
    },
  };
}

/** TextField: Single- or multi-line text input. variant controls keyboard/display mode. */
export function TextField(opts: {
  value: string | DataBinding;
  label?: string;
  variant?: "shortText" | "longText" | "number" | "obscured";
  placeholder?: string;
  validationRegexp?: string;
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "TextField",
    props: {
      value: opts.value,
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.variant !== undefined && { variant: opts.variant }),
      ...(opts.placeholder !== undefined && { placeholder: opts.placeholder }),
      ...(opts.validationRegexp !== undefined && { validationRegexp: opts.validationRegexp }),
      ...(opts.props ?? {}),
    },
  };
}

/** Shape of a single option in a ChoicePicker. ← Correct from Task 1 findings if needed. */
export interface ChoiceOption {
  label: string;
  value: string;
}

/**
 * ChoicePicker: Single- or multi-select from a static list of options.
 * `mutuallyExclusive` → value is a single string; `multipleSelection` → string[].
 */
export function ChoicePicker(opts: {
  options: ChoiceOption[];
  value: string | string[] | DataBinding;
  variant: "mutuallyExclusive" | "multipleSelection";
  label?: string;
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "ChoicePicker",
    props: {
      options: opts.options,
      value: opts.value,
      variant: opts.variant,
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.props ?? {}),
    },
  };
}

/** DateTimeInput: Date and/or time picker. `value` is ISO-8601. */
export function DateTimeInput(opts: {
  value: string | DataBinding;
  enableDate?: boolean;
  enableTime?: boolean;
  label?: string;
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "DateTimeInput",
    props: {
      value: opts.value,
      ...(opts.enableDate !== undefined && { enableDate: opts.enableDate }),
      ...(opts.enableTime !== undefined && { enableTime: opts.enableTime }),
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.props ?? {}),
    },
  };
}

/**
 * Slider: Interactive numeric range input. Unlike the display-only ProgressBar,
 * Slider is an input — the user can drag it. With autoCommit, drags fire
 * "$autoCommit" to the worker.
 */
export function Slider(opts: {
  value: number | DataBinding;
  min?: number;
  max?: number;
  step?: number;
  label?: string;
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "Slider",
    props: {
      value: opts.value,
      ...(opts.min !== undefined && { min: opts.min }),
      ...(opts.max !== undefined && { max: opts.max }),
      ...(opts.step !== undefined && { step: opts.step }),
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.props ?? {}),
    },
  };
}
```

- [ ] **Step 4: Add the five builders to extension-host.ts**

Open `src/agent/extension-host.ts`. Find the import line for tree builders and add the five new names:

```typescript
import {
  Text, Row, Column, Button, List, bind,
  Card, Image, Icon, Divider, ProgressBar,      // Phase 2
  CheckBox, TextField, ChoicePicker, DateTimeInput, Slider, // Phase 3
} from "./widgets/tree";
```

Then in the `wrapped["ui"]` assignment add the five names (keep the existing ones):

```typescript
wrapped["ui"] = {
  Text, Row, Column, Button, List, bind,
  Card, Image, Icon, Divider, ProgressBar,
  CheckBox, TextField, ChoicePicker, DateTimeInput, Slider, // Phase 3
  history: () => deps.getHistory(),
};
```

- [ ] **Step 5: Run tree tests to verify they pass**

```bash
npx vitest run tests/a2ui-tree-phase3.test.ts
```

Expected: PASS.

- [ ] **Step 6: Run the full unit suite**

```bash
npm test
```

Expected: PASS.

- [ ] **Step 7: Build check**

```bash
npm run build
```

Expected: PASS — `tsc --noEmit` clean; no unused parameters (all optional spreads are consumed).

- [ ] **Step 8: Commit**

```bash
git add src/agent/widgets/tree.ts src/agent/extension-host.ts tests/a2ui-tree-phase3.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): tree builders for CheckBox, TextField, ChoicePicker, DateTimeInput, Slider

Phase 3 input-component builders. All leaf nodes; all values accept DataBinding.
ChoiceOption type exported for ChoicePicker options. Extends pi.ui in extension-host.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 6: FormWidget + sample extension

**Files:**
- Create: `src/agent/widgets/form-widget.ts`
- Create: `src/extensions-default/sample-form.ts`
- Modify: `src/agent/worker.ts`
- Modify: `src/ui/renderers/builtins.tsx`
- Create: `tests/a2ui-form-widget.test.ts`

- [ ] **Step 1: Write the failing widget tests**

Create `tests/a2ui-form-widget.test.ts`:

```typescript
import { describe, it, expect } from "vitest";
import { FormWidget } from "../src/agent/widgets/form-widget";
import { Surface } from "../src/agent/widgets/surface";
import type { A2uiWireMessage, A2uiActionMessage } from "../src/ui/a2ui/protocol";

describe("FormWidget", () => {
  function makeSurface() {
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    return { surface, ops };
  }

  it("render() emits createSurface with autoCommit: true", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "Test Form" });
    w.render(surface);
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.autoCommit).toBe(true);
  });

  it("render() component tree includes CheckBox, TextField, ChoicePicker, Slider, Button", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "Test" });
    w.render(surface);
    const uc = ops.find((m) => m.updateComponents !== undefined);
    const types = uc?.updateComponents?.components.map((c) => c.component) ?? [];
    expect(types).toContain("CheckBox");
    expect(types).toContain("TextField");
    expect(types).toContain("ChoicePicker");
    expect(types).toContain("Slider");
    expect(types).toContain("Button"); // submit
  });

  it("render() seeds data model with /name, /active, /priority, /weight", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "T" });
    w.render(surface);
    const paths = ops
      .filter((m) => m.updateDataModel !== undefined)
      .map((m) => m.updateDataModel?.path);
    expect(paths).toContain("/name");
    expect(paths).toContain("/active");
    expect(paths).toContain("/priority");
    expect(paths).toContain("/weight");
  });

  it("onAction('$autoCommit') calls surface.setData with the given path+value (SC2–SC5)", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "T" });
    w.render(surface);
    ops.length = 0; // clear setup ops

    const action: A2uiActionMessage = {
      name: "$autoCommit",
      surfaceId: "s1",
      sourceComponentId: "root.1",
      timestamp: "2026-06-01T00:00:00.000Z",
      context: { path: "/name", value: "Alice" },
    };
    w.onAction(action);

    expect(ops).toHaveLength(1);
    const update = ops[0] as { updateDataModel?: { path?: string; value?: unknown } };
    expect(update.updateDataModel?.path).toBe("/name");
    expect(update.updateDataModel?.value).toBe("Alice");
  });

  it("onAction('submit') calls onSubmit with the current snapshot (SC7)", () => {
    const { surface, ops } = makeSurface();
    let submitted: Record<string, unknown> | null = null;
    const w = new FormWidget({
      title: "T",
      onSubmit: (data) => { submitted = data; },
    });
    w.render(surface);

    // Apply an autoCommit to set a field value
    w.onAction({
      name: "$autoCommit",
      surfaceId: "s1",
      sourceComponentId: "c",
      timestamp: "t",
      context: { path: "/name", value: "Bob" },
    });

    // Submit
    ops.length = 0;
    w.onAction({
      name: "submit",
      surfaceId: "s1",
      sourceComponentId: "btn",
      timestamp: "t",
      context: {},
    });

    expect(submitted).not.toBeNull();
    // snapshot should contain the autoCommit'd value
    expect(submitted?.["/name"]).toBe("Bob");
    // submit also deletes the surface
    const deleted = ops.some((m) => m.deleteSurface !== undefined);
    expect(deleted).toBe(true);
  });

  it("onAction for unknown event name is a no-op (no throw)", () => {
    const { surface } = makeSurface();
    const w = new FormWidget({ title: "T" });
    w.render(surface);
    expect(() =>
      w.onAction({
        name: "unknown",
        surfaceId: "s1",
        sourceComponentId: "c",
        timestamp: "t",
        context: {},
      }),
    ).not.toThrow();
  });
});
```

- [ ] **Step 2: Run to verify it fails**

```bash
npx vitest run tests/a2ui-form-widget.test.ts
```

Expected: FAIL — `Cannot find module '../src/agent/widgets/form-widget'`.

- [ ] **Step 3: Implement FormWidget**

Create `src/agent/widgets/form-widget.ts`:

```typescript
import { Surface } from "./surface";
import {
  Card,
  Column,
  Row,
  Text,
  CheckBox,
  TextField,
  ChoicePicker,
  Slider,
  Button,
  bind,
} from "./tree";
import type { Widget } from "./widget";
import type { A2uiActionMessage } from "../../ui/a2ui/protocol";

export interface FormWidgetInit {
  title: string;
  onSubmit?: (data: Record<string, unknown>) => void;
}

export class FormWidget implements Widget {
  private surface: Surface | undefined;

  constructor(private readonly init: FormWidgetInit) {}

  render(surface: Surface): void {
    this.surface = surface;

    const tree = Card({
      child: Column({
        children: [
          Text(this.init.title, { variant: "h3" }),
          TextField({ value: bind("/name"), label: "Name" }),
          CheckBox({ label: "Active", value: bind("/active") }),
          ChoicePicker({
            label: "Priority",
            options: [
              { label: "Low", value: "low" },
              { label: "Medium", value: "medium" },
              { label: "High", value: "high" },
            ],
            value: bind("/priority"),
            variant: "mutuallyExclusive",
          }),
          Slider({ label: "Weight (0–100)", value: bind("/weight"), min: 0, max: 100, step: 1 }),
          Row({
            children: [
              Button({
                child: Text("Submit"),
                action: { event: { name: "submit" } },
              }),
            ],
          }),
        ],
      }),
    });

    surface.create(
      tree,
      { "/name": "", "/active": false, "/priority": "low", "/weight": 50 },
      { autoCommit: true },
    );
  }

  onAction(action: A2uiActionMessage): void {
    if (action.name === "$autoCommit") {
      const { path, value } = action.context as { path: string; value: unknown };
      this.surface?.setData(path, value);
      return;
    }
    if (action.name === "submit") {
      this.init.onSubmit?.(this.surface?.snapshot() ?? {});
      this.surface?.delete();
    }
  }
}
```

- [ ] **Step 4: Run the widget tests to verify they pass**

```bash
npx vitest run tests/a2ui-form-widget.test.ts
```

Expected: PASS.

- [ ] **Step 5: Create the sample form extension**

Create `src/extensions-default/sample-form.ts`. Mirror the cast pattern from `sample-checklist.ts` exactly:

```typescript
import { FormWidget } from "../agent/widgets/form-widget";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { CustomMessageLite } from "../agent/widgets/widget";

// Cast type for PiDroid-extended pi APIs not on ExtensionAPI upstream.
type PiExtended = {
  registerMessageRenderer: (
    type: string,
    factory: (msg: CustomMessageLite, surface: unknown) => unknown,
  ) => void;
  sendMessage: (msg: {
    customType: string;
    display: boolean;
    content: string;
    details: unknown;
  }) => void;
};

export function sampleFormFactory(pi: ExtensionAPI): void {
  (pi as unknown as PiExtended).registerMessageRenderer("form", (_message, surface) => {
    const widget = new FormWidget({
      title: "Sample Form",
      onSubmit: (data) => {
        (pi as unknown as PiExtended).sendMessage({
          customType: "form",
          display: false,
          content: `Form submitted: name="${String(data["/name"])}", active=${String(data["/active"])}, priority="${String(data["/priority"])}", weight=${String(data["/weight"])}`,
          details: data,
        });
      },
    });
    return widget;
  });

  pi.registerCommand("form", {
    description: "Open an interactive form surface with autoCommit inputs",
    handler: async (_args, _ctx) => {
      (pi as unknown as PiExtended).sendMessage({
        customType: "form",
        display: true,
        content: "Form surface opened",
        details: {},
      });
    },
  });
}
```

> **If the cast pattern in `sample-checklist.ts` differs** (e.g., uses a different type alias name or cast structure), open that file and copy its exact pattern, then apply it here.

- [ ] **Step 6: Register the extension in worker.ts**

Open `src/agent/worker.ts`. Find the import for `sampleProgressFactory` and add `sampleFormFactory` immediately below:

```typescript
import { sampleProgressFactory } from "../extensions-default/sample-progress";
import { sampleFormFactory } from "../extensions-default/sample-form"; // Phase 3
```

Find the `OPFSResourceLoader` constructor call (where `sampleChecklistFactory` and `sampleProgressFactory` are listed). Add `sampleFormFactory` as the next entry:

```typescript
const resourceLoader = new OPFSResourceLoader(undefined, extDeps, [
  { name: "sample-checklist", factory: sampleChecklistFactory as never },
  { name: "sample-progress", factory: sampleProgressFactory as never },
  { name: "sample-form", factory: sampleFormFactory as never }, // Phase 3
]);
```

- [ ] **Step 7: Register "form" in builtins.tsx**

Open `src/ui/renderers/builtins.tsx`. Add the registration after `"imgtest"`:

```typescript
registerMessageRenderer("form", (_data, entryId) => (
  <A2uiSurfaceContainer entryId={entryId} />
));
```

- [ ] **Step 8: Run build + full unit suite**

```bash
npm run build && npm test
```

Expected: PASS. The `_args` and `_ctx` parameters in the command handler are correctly prefixed with `_` and exempt from `noUnusedParameters`. Verify that the `PiExtended` cast compiles cleanly.

- [ ] **Step 9: Commit**

```bash
git add src/agent/widgets/form-widget.ts src/extensions-default/sample-form.ts \
        src/agent/worker.ts src/ui/renderers/builtins.tsx tests/a2ui-form-widget.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): FormWidget + sample-form extension — autoCommit multi-input surface

FormWidget builds Card/Column/[TextField/CheckBox/ChoicePicker/Slider/Button] with
autoCommit:true. onAction("$autoCommit") syncs authoritative copy; "submit" calls
onSubmit(snapshot) and deletes the surface. /form command drives the widget.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 7: E2E tests

**Files:**
- Create: `tests/e2e/a2ui-phase3.spec.ts`

The E2E tests verify the autoCommit round-trip: user input → local model mutation → renderer fires `"$autoCommit"` → worker calls `surface.setData()` → `updateDataModel` lands in `surfaceStore`. The observable is `window.__pidroidTest.getAllSurfaceMessages()` (the test seam added in Phase 2) — we assert on `updateDataModel` ops arriving AFTER the interaction, which proves the full round-trip worked.

- [ ] **Step 0: Read the Phase 2 E2E spec for patterns**

```bash
cat tests/e2e/a2ui-phase2.spec.ts
```

Identify:
- How `getAllSurfaceMessages()` is called from the page.
- How user interactions (click, fill) are performed.
- The `composer-input` / `composer-send` test IDs.

Use those patterns verbatim below.

- [ ] **Step 1: Write the Playwright spec**

Create `tests/e2e/a2ui-phase3.spec.ts`:

```typescript
import { test, expect } from "@playwright/test";
import type { A2uiWireMessage } from "../../src/ui/a2ui/protocol";

// Helper: returns all surface messages from the test seam, filtered to a given surfaceId prefix.
async function getSurfaceDataModelOps(
  page: import("@playwright/test").Page,
  pathPrefix: string,
): Promise<Array<{ path?: string; value?: unknown }>> {
  const all = await page.evaluate(() =>
    (window as { __pidroidTest?: { getAllSurfaceMessages?: () => unknown[] } })
      .__pidroidTest?.getAllSurfaceMessages?.() ?? [],
  ) as A2uiWireMessage[];
  return all
    .filter((m) => m.updateDataModel?.path?.startsWith(pathPrefix))
    .map((m) => ({ path: m.updateDataModel?.path, value: m.updateDataModel?.value }));
}

test.describe("A2UI Phase 3 — autoCommit inputs", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/");
    // Open the form surface
    await page.getByTestId("composer-input").fill("/form");
    await page.getByTestId("composer-send").click();
    // Wait for the surface to appear (TextField should be visible)
    await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 5000 });
  });

  test("TextField autoCommit: typing syncs /name to the worker (SC3)", async ({ page }) => {
    const field = page.locator("input[type='text']").first();
    await field.fill("Alice");
    await field.blur();

    // Allow the $autoCommit round-trip to complete
    await page.waitForTimeout(300);

    const ops = await getSurfaceDataModelOps(page, "/name");
    const latest = ops.at(-1);
    expect(latest?.path).toBe("/name");
    expect(latest?.value).toBe("Alice");
  });

  test("CheckBox autoCommit: toggling syncs /active to the worker (SC2)", async ({ page }) => {
    // ← The CheckBox selector depends on what @a2ui/react renders (input[type='checkbox'] or similar).
    //   If the selector doesn't match, inspect the DOM and update.
    const checkbox = page.locator("input[type='checkbox']").first();
    const initialChecked = await checkbox.isChecked();
    await checkbox.click();
    await page.waitForTimeout(300);

    const ops = await getSurfaceDataModelOps(page, "/active");
    const latest = ops.at(-1);
    expect(latest?.path).toBe("/active");
    expect(latest?.value).toBe(!initialChecked);
  });

  test("Slider autoCommit: moving syncs /weight to the worker (SC5)", async ({ page }) => {
    // ← Slider selector depends on basicCatalog rendering. Adjust if needed.
    const slider = page.locator("input[type='range']").first();
    await slider.fill("75");
    await slider.dispatchEvent("input");
    await slider.blur();
    await page.waitForTimeout(300);

    const ops = await getSurfaceDataModelOps(page, "/weight");
    const latest = ops.at(-1);
    expect(latest?.path).toBe("/weight");
    // Value arrives as a number; 75 is within 0–100 range.
    expect(Number(latest?.value)).toBe(75);
  });

  test("ChoicePicker autoCommit: selecting syncs /priority to the worker (SC4)", async ({ page }) => {
    // ← ChoicePicker selector: select element, radio group, or custom widget.
    //   Adjust to the actual DOM produced by @a2ui/react's ChoicePicker.
    const select = page.locator("select").first();
    if (await select.count() > 0) {
      await select.selectOption("medium");
    } else {
      // If rendered as radio buttons or custom list:
      await page.getByText("Medium").click();
    }
    await page.waitForTimeout(300);

    const ops = await getSurfaceDataModelOps(page, "/priority");
    const latest = ops.at(-1);
    expect(latest?.path).toBe("/priority");
    expect(latest?.value).toBe("medium");
  });

  test("Submit button: onSubmit receives current snapshot and surface is deleted", async ({ page }) => {
    // Set a known value first
    const field = page.locator("input[type='text']").first();
    await field.fill("Charlie");
    await field.blur();
    await page.waitForTimeout(200);

    // Click submit
    await page.getByRole("button", { name: "Submit" }).click();
    await page.waitForTimeout(300);

    // Surface should be gone — the TextField should no longer be visible
    await expect(page.locator("input[type='text']").first()).not.toBeVisible({ timeout: 2000 });

    // A display:false sendMessage should have been captured
    // (the form extension records the submit via pi.sendMessage({ display: false }))
    const ops = await page.evaluate(() =>
      (window as { __pidroidTest?: { getAllSurfaceMessages?: () => unknown[] } })
        .__pidroidTest?.getAllSurfaceMessages?.() ?? [],
    ) as A2uiWireMessage[];
    const deletedOp = ops.some((m) => m.deleteSurface !== undefined);
    expect(deletedOp).toBe(true);
  });
});
```

- [ ] **Step 2: Run the E2E spec**

```bash
npm run test:e2e -- a2ui-phase3
```

Expected: PASS. If a selector doesn't match (e.g., ChoicePicker uses a custom widget rather than `<select>`), inspect the DOM and update the selector — the assertion (value sync) is the invariant, the selector is the implementation detail.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/a2ui-phase3.spec.ts
git commit -m "$(cat <<'EOF'
test(a2ui): Phase 3 e2e — autoCommit round-trips for CheckBox, TextField, ChoicePicker, Slider

Verifies the full $autoCommit loop: user input → renderer fires "$autoCommit" →
worker setData() → updateDataModel observed via test seam. Also verifies Submit
collects snapshot and deletes surface.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 8: Android emulator verification (MANDATORY)

**Files:** none + `tests/android/a2ui-phase3.spec.ts`

Changes in Tasks 2–6 modify `src/agent/widgets/` and `src/ui/renderers/A2uiSurfaceContainer.tsx`. Both paths are exercised on Android: the worker-side autoCommit handling runs in the agent worker, and the renderer-side subscription runs in the WebView. Per AGENTS.md: **Android verification is mandatory for changes to `src/agent/**`.**

- [ ] **Step 1: Confirm an emulator is running**

```bash
$HOME/Android/Sdk/platform-tools/adb devices
```

Expected: at least one device listed. If empty:
```bash
emulator -list-avds
emulator -avd <name> -no-snapshot-load &
adb wait-for-device
```

If no emulator is available, **REPORT BLOCKED — do not skip**.

- [ ] **Step 2: Write the Android mirror spec**

Create `tests/android/a2ui-phase3.spec.ts`. Copy the `beforeEach`/`afterEach` boilerplate (force-stop + clear data + navigate) from the nearest existing Android spec (e.g., `tests/android/a2ui-checklist.spec.ts` or `tests/android/a2ui-phase2.spec.ts`), then add these tests:

```typescript
import { test, expect } from "@playwright/test";
import type { A2uiWireMessage } from "../../src/ui/a2ui/protocol";

// ← Copy beforeEach/afterEach from nearest existing android spec for force-stop,
//   clear data, and navigation setup. Do not introduce new patterns.

test("form surface renders with inputs on Android WebView", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("composer-input").fill("/form");
  await page.getByTestId("composer-send").click();

  // At minimum, a TextField should appear
  await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 10000 });
});

test("TextField autoCommit round-trip on Android (SC3)", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("composer-input").fill("/form");
  await page.getByTestId("composer-send").click();
  await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 10000 });

  const field = page.locator("input[type='text']").first();
  await field.fill("Android");
  await field.blur();
  await page.waitForTimeout(500); // Android WebView may be slower

  const ops = await page.evaluate(() =>
    (window as { __pidroidTest?: { getAllSurfaceMessages?: () => unknown[] } })
      .__pidroidTest?.getAllSurfaceMessages?.() ?? [],
  ) as A2uiWireMessage[];
  const nameOps = ops.filter((m) => m.updateDataModel?.path === "/name");
  const latest = nameOps.at(-1);
  expect(latest?.value).toBe("Android");
});

test("Submit deletes surface on Android", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("composer-input").fill("/form");
  await page.getByTestId("composer-send").click();
  await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 10000 });

  await page.getByRole("button", { name: "Submit" }).click();
  await page.waitForTimeout(500);

  await expect(page.locator("input[type='text']").first()).not.toBeVisible({ timeout: 3000 });
});
```

- [ ] **Step 3: Run the fast Android subset, then the full suite**

```bash
npm run test:android:bash
npm run test:android
```

Expected: PASS. Budget ~90 s + ~5 min.

If the TextField interaction produces no `updateDataModel` on Android: check that the `$autoCommit` action dispatcher (`getRpcClientForRenderers().sendSurfaceAction`) is reachable inside the WebView's MessagePort bridge. The MessagePort hop is the same as Phase 1 actions — if checklist toggle works on Android, `$autoCommit` should work too.

- [ ] **Step 4: Commit**

```bash
git add tests/android/a2ui-phase3.spec.ts
git commit -m "$(cat <<'EOF'
test(a2ui): Android emulator verification for Phase 3 autoCommit inputs

Exercises TextField autoCommit round-trip and surface deletion on the real
Android WebView — MessagePort hops, CSP, and structured-clone confirmed green.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 9 (CUTTABLE): Checklist migration to native CheckBox + autoCommit

**Cut condition:** If scope is tight, cut this task. Phase 3's success criteria (SC1–SC12) are fully met without it. SC13 is the only criterion that depends on this task.

**Files:**
- Modify: `src/agent/widgets/checklist/widget.ts`

**What changes:** The checklist widget currently wraps each row in a `Button` to receive toggle events. With `autoCommit`, `CheckBox` components can notify the worker directly — no `Button` wrapper per row. The user-visible behaviour (toggle persists) is identical; the interaction model (click checkbox directly) is more natural.

- [ ] **Step 1: Write the failing unit tests for the updated widget**

Open `tests/a2ui-checklist-widget.test.ts` (Phase 1 file). Find the test that asserts the component tree contains `Button` nodes per row. Add a new `describe` block for the migrated widget:

```typescript
describe("ChecklistWidget (Phase 3: CheckBox + autoCommit)", () => {
  function makeWidget(items = [
    { id: "a", label: "Buy milk", done: false },
    { id: "b", label: "Walk dog", done: true },
  ]) {
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    const widget = new ChecklistWidget(
      { listId: "l1", items },
      (updated) => { /* persist stub */ void updated; },
    );
    widget.render(surface);
    return { widget, surface, ops };
  }

  it("render() emits createSurface with autoCommit: true", () => {
    const { ops } = makeWidget();
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.autoCommit).toBe(true);
  });

  it("render() uses CheckBox component (not Button) in the item template", () => {
    const { ops } = makeWidget();
    const uc = ops.find((m) => m.updateComponents !== undefined);
    const types = uc?.updateComponents?.components.map((c) => c.component) ?? [];
    expect(types).toContain("CheckBox");
    expect(types).not.toContain("Button");
  });

  it("onAction('$autoCommit') for /items/0/done persists the toggle", () => {
    const persisted: unknown[] = [];
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    const widget = new ChecklistWidget(
      { listId: "l1", items: [{ id: "a", label: "Buy milk", done: false }] },
      (items) => persisted.push(items),
    );
    widget.render(surface);
    ops.length = 0;

    widget.onAction({
      name: "$autoCommit",
      surfaceId: "s1",
      sourceComponentId: "root.tmpl",
      timestamp: "t",
      context: { path: "/items/0/done", value: true },
    });

    expect(persisted).toHaveLength(1);
    expect((persisted[0] as Array<{ done: boolean }>)[0].done).toBe(true);
  });

  it("onAction('$autoCommit') with non-done path is a no-op", () => {
    const persisted: unknown[] = [];
    const { widget } = makeWidget();
    // Sending a path we don't care about should not throw or persist
    expect(() =>
      widget.onAction({
        name: "$autoCommit",
        surfaceId: "s1",
        sourceComponentId: "c",
        timestamp: "t",
        context: { path: "/items/0/label", value: "ignored" },
      }),
    ).not.toThrow();
    expect(persisted).toHaveLength(0);
  });
});
```

- [ ] **Step 2: Run to verify the new tests fail**

```bash
npx vitest run tests/a2ui-checklist-widget.test.ts
```

Expected: the new tests FAIL; existing Phase 1 tests still PASS.

- [ ] **Step 3: Migrate ChecklistWidget**

Open `src/agent/widgets/checklist/widget.ts`. Replace the `render` method and `onAction` method entirely:

```typescript
import { Surface } from "../surface";
import { Column, CheckBox, List, bind } from "../tree";
import type { Widget } from "../widget";
import type { A2uiActionMessage } from "../../../ui/a2ui/protocol";
import type { ChecklistItem } from "./reconstruct";

export interface ChecklistInit {
  listId: string;
  items: ChecklistItem[];
}

export class ChecklistWidget implements Widget {
  private items: ChecklistItem[];
  private surface: Surface | undefined;

  constructor(
    init: ChecklistInit,
    private readonly persist: (items: ChecklistItem[]) => void,
  ) {
    this.items = [...init.items];
  }

  render(surface: Surface): void {
    this.surface = surface;

    const tree = Column({
      children: [
        List({
          path: "/items",
          itemTemplate: CheckBox({
            label: bind("label"),
            value: bind("done"),
          }),
        }),
      ],
    });

    surface.create(
      tree,
      {
        "/items": this.items.map(({ id, label, done }) => ({ id, label, done })),
      },
      { autoCommit: true },
    );
  }

  onAction(action: A2uiActionMessage): void {
    // "$autoCommit" arrives when a CheckBox changes locally.
    // Path is "/items/<index>/done" — parse index and sync authoritative copy.
    if (action.name !== "$autoCommit" || !this.surface) return;

    const { path, value } = action.context as { path: string; value: unknown };
    const match = /^\/items\/(\d+)\/done$/.exec(path);
    if (!match) return; // not a done-field change — ignore

    const idx = parseInt(match[1]!, 10);
    if (idx < 0 || idx >= this.items.length) {
      console.warn(`[a2ui] checklist $autoCommit: index ${idx} out of range (len ${this.items.length})`);
      return;
    }

    this.items[idx] = { ...this.items[idx]!, done: Boolean(value) };
    this.persist(this.items.map(({ id, label, done }) => ({ id, label, done })));
  }
}
```

- [ ] **Step 4: Run all unit tests**

```bash
npm test
```

Expected: PASS. The old Phase 1 checklist-widget tests that asserted `Button` nodes or `"toggle"` events now need updating. Find them in `tests/a2ui-checklist-widget.test.ts` and update:
- Replace assertions on `Button` components with assertions on `CheckBox`.
- Replace `onAction("toggle", { itemId: "a" })` with `onAction("$autoCommit", { path: "/items/0/done", value: true })`.
- Remove the `mark` field assertions (the `markStr` helper and `mark` field are no longer part of the model).

Re-run `npm test` until PASS.

- [ ] **Step 5: Run the E2E tests**

```bash
npm run test:e2e
```

If the Phase 1 checklist E2E test clicks a `Button` to toggle, it will fail. Open `tests/e2e/a2ui-checklist.spec.ts` and update the toggle interaction to check/uncheck the `CheckBox` directly:

```typescript
// Old (Phase 1):
await page.getByRole("button").first().click();

// New (Phase 3):
await page.locator("input[type='checkbox']").first().click();
```

Re-run `npm run test:e2e` until PASS.

- [ ] **Step 6: Android verification**

```bash
npm run test:android:bash
npm run test:android
```

Expected: PASS. The checklist toggle on Android now uses CheckBox click rather than Button click — verify the autoCommit round-trip works on the real WebView.

- [ ] **Step 7: Commit**

```bash
git add src/agent/widgets/checklist/widget.ts tests/a2ui-checklist-widget.test.ts \
        tests/e2e/a2ui-checklist.spec.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): migrate ChecklistWidget to native CheckBox + autoCommit

Replaces Button-row-per-item with CheckBox bound to /items/<n>/done.
autoCommit:true surfaces the toggle to the worker via $autoCommit without
a Button click. Tests and E2E updated to match the new interaction model.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

## Self-Review

**1. Spec coverage.** Walking `docs/superpowers/specs/2026-06-01-extension-ui-a2ui-phase-3-design.md`:
- §1 autoCommit mechanism → Tasks 2 (wire + Surface), 3 (renderer). ✓
- §2 Catalog additions (5 types) → Task 4. ✓
- §3 Tree builders → Task 5. ✓
- §4 Sample form widget → Task 6. ✓
- §5 Checklist migration → Task 9 (cuttable). ✓
- SC6 (DateTimeInput) — interactive E2E deferred; catalog + builder coverage in Tasks 4+5. Documented above.

**2. Placeholder scan.** The `// ← Task 1` markers in Tasks 3 and 5 are **reconciliation gates**, not placeholders — each names the exact field to check. No "TBD", no "implement later", no "similar to Task N".

**3. Type consistency.**
- `Surface.create()` gains `options?: { autoCommit?: boolean }` in Task 2; `FormWidget.render()` calls `surface.create(tree, data, { autoCommit: true })` in Task 6. ✓
- `FormWidget.onAction("$autoCommit")` reads `action.context as { path: string; value: unknown }` — matches the action shape fired by the renderer in Task 3. ✓
- `ChecklistWidget` (Task 9) uses the same `onAction("$autoCommit")` pattern with a path regex `/items/<n>/done`. ✓
- `ChoiceOption` is exported from `tree.ts` (Task 5) and used in `FormWidget` (Task 6). ✓
- `SurfaceStore.getAutoCommit()` added in Task 2; called in Task 3 inside `A2uiSurfaceContainer`. ✓

---

## Task 1 Findings

```
- MessageProcessor local-change hook: NONE — DataModel.subscribe exists but is per-path only;
  no global all-changes subscription. Revised approach: subscribe to each known data path.
- Hook lives on: N/A
- Callback signature: (value: T | undefined) => void per path — DataSubscription<T>.unsubscribe()
- Returns unsubscribe function: yes (DataSubscription extends Subscription with unsubscribe())
- createSurface schema: permissive for KNOWN fields; sendDataModel?: boolean is already a valid
  field in A2UI's strict Zod schema — use it instead of a custom autoCommit field.
- Revised wire strategy: Surface.create({ autoCommit: true }) maps to createSurface.sendDataModel: true.
  No custom protocol field needed. SurfaceStore.getAutoCommit() reads createSurface.sendDataModel.
- Revised renderer approach: subscribe to each path from surfaceStore.getDataPaths(surfaceId) via
  surface.dataModel.subscribe(). Use isProcessingWorkerUpdateRef flag (set true around processMessages())
  to suppress worker-initiated changes and prevent the $autoCommit feedback loop.
- NEW SurfaceStore method needed: getDataPaths(surfaceId) — returns paths from all updateDataModel msgs.
- CheckBox props: label: string|DataBinding (REQUIRED), value: boolean|DataBinding (REQUIRED)
- TextField props: label: string (REQUIRED — not optional), value: string|DataBinding (optional),
  variant?: "longText"|"number"|"shortText"|"obscured"
- ChoicePicker option shape: { value: string (required), label: string|DataBinding (required) }
- ChoicePicker value type: string[] (ALWAYS an array — mutuallyExclusive uses single-element array)
- DateTimeInput props: value: string|DataBinding (required), enableDate?: boolean, enableTime?: boolean,
  min?: string, max?: string, label?: string
- Slider props: value: number|DataBinding (required), max: number|DataBinding (REQUIRED — not optional),
  min?: number, step?: number, label?: string
- Action dispatch in container: getRpcClientForRenderers().sendSurfaceAction(action as ...) — cast needed
- MessageProcessor constructor: (catalogs: Catalog<T>[], actionHandler?: ActionListener)
- useEffect already imported in container: no — must add
- surfaceStore already imported in container: yes
- Path C available: no (no global hook) — use per-path DataModel.subscribe + isProcessingWorkerUpdateRef
```

---

## Execution Handoff

Plan complete and saved to `docs/superpowers/plans/2026-06-01-extension-ui-a2ui-phase-3.md`. Two execution options:

**1. Subagent-Driven (recommended)** — Fresh subagent per task, review between tasks. Best here: Task 1's live verification resolves the MessageProcessor hook API before the renderer code in Task 3 is written.

**2. Inline Execution** — Execute in this session using `superpowers:executing-plans`, batch execution with checkpoints.

Which approach?

---

## Phase 3 Completion Summary

**Completed:** 2026-06-02. All 9 tasks delivered (Task 9 delivered after initial PR merge). All success criteria SC1–SC13 met.

### Success Criteria Verification

| Criterion | Status | Notes |
|---|---|---|
| **SC1** — Catalog extended: `PIDROID_CATALOG_TYPES.length === 14` | ✅ | Asserted in `tests/a2ui-catalog-phase3.test.tsx` |
| **SC2** — CheckBox autoCommit fires `updateDataModel` for `/active` | ✅ | `tests/e2e/a2ui-phase3.spec.ts` + Android emulator spec |
| **SC3** — TextField autoCommit fires `updateDataModel` for `/name` | ✅ | `tests/e2e/a2ui-phase3.spec.ts` + Android emulator spec |
| **SC4** — ChoicePicker autoCommit fires `updateDataModel` for `/priority` | ✅ | `tests/e2e/a2ui-phase3.spec.ts` |
| **SC5** — Slider autoCommit fires `updateDataModel` for `/weight` | ✅ | `tests/e2e/a2ui-phase3.spec.ts` |
| **SC6** — DateTimeInput cataloged: `pidroidCatalog.components.get("DateTimeInput")` non-null | ✅ | Catalog + builder in Tasks 4+5; interactive E2E deferred as planned |
| **SC7** — Submit collects full snapshot and calls `onSubmit` | ✅ | `tests/a2ui-form-widget.test.ts` — snapshot verified for all 4 fields |
| **SC8** — Phase 1+2 regression-free | ✅ | `npm test` — 1186/1186 passed; no existing test changed meaning |
| **SC9** — Unit: `npm test` PASS | ✅ | 1186/1186 passed (118 files) |
| **SC10** — Build/type: `npm run build` PASS | ✅ | `tsc --noEmit` clean, strict mode |
| **SC11** — E2E: Phase 3 spec PASS | ✅ | `tests/e2e/a2ui-phase3.spec.ts` — 5 tests passed |
| **SC12** — Android: `test:android:bash` and `test:android` PASS | ✅ | 14 files, 52 passed, 1 skipped (pre-existing unrelated skip) |
| **SC13** — Checklist migration to native `CheckBox` | ✅ | `src/agent/widgets/checklist/widget.ts` + `tests/a2ui-checklist-widget.test.ts` + E2E + Android; delivered in follow-up commit `27372f4` |

### Explicit Non-Goals Confirmed Not Shipped

`DateTimeInput` interactive E2E (browser-platform-specific picker UI, deferred as planned). Local/custom functions; `checks`/`VALIDATION_FAILED`; out-of-chat slot/overlay placement; theming wire schema; `@pidroid/widgets` package. None shipped. Each remains deferred per the spec's Conformance Map.

---

### Divergences from Plan

**1. Renderer approach revised by Task 1 findings — per-path subscribe, not global hook**

The plan's Task 3 described a "global all-changes subscription hook" on `DataModel`. Task 1's live spike found no such hook exists — only per-path `DataModel.subscribe(path, callback)`. Revised approach: after `processMessages()`, read the current paths from `surfaceStore.getDataPaths(surfaceId)` and subscribe to each individually. An `isProcessingWorkerUpdateRef` flag (set `true` inside `processMessages()`) suppresses worker-initiated updates to prevent the `$autoCommit` feedback loop. This required adding `SurfaceStore.getDataPaths()` (not in the original plan) alongside `getAutoCommit()`.

**2. Worker boot marker gate removed — critical infrastructure fix**

A pre-existing commit (`4c5dda4 fix(worker): suppress expected noise in E2E test logs`) had wrapped the `AGENT_WORKER_BOOT_MARKER` log in `if (import.meta.env.PIDROID_TEST_SEAM !== "1")`. Since Android test APKs are built with `PIDROID_TEST_SEAM=1`, the marker was tree-shaken from the worker bundle and never appeared in logcat — causing all 11 existing Android specs to time out at boot-wait. Fixed by removing the guard; the boot marker now logs unconditionally. The Playwright E2E fixture already suppresses `[pidroid]` console messages independently, so this adds only one harmless extra log line in E2E output. Committed as `16cb0b0 fix(worker): restore boot marker log in test APKs`.

**3. Task 9: `$autoCommit` delivers the full `/items` array, not a leaf path**

The plan's Task 9 described handling `"/items/<n>/done"` leaf paths in `ChecklistWidget.onAction`. In practice, A2UI's signal system notifies ancestor subscribers when a list element changes, so clicking a checkbox fires the subscription on `/items` with the full current array — not `/items/0/done`. The `onAction` handler was written to accept both the `/items` full-array path (primary) and the `/items/<n>/done` leaf path (fallback), and tests were updated to match the actual runtime shape.

**4. `ChoicePicker` autoCommit value shape is always `string[]`**

The plan's SC4 stated `surface.setData("/priority", <string>)`. The actual A2UI v0.9 spec uses `string[]` for all `ChoicePicker` values, including `mutuallyExclusive`; selecting "medium" emits `["medium"]`, not `"medium"`. The E2E and unit tests were written accordingly (`value: ["medium"]`). The SC4 description in the plan is imprecise; the implementation is correct per the upstream spec.

---

### Deferred Items (carried to later phases)

- **`DateTimeInput` interactive E2E** — browser-platform-specific date picker UI makes reliable E2E difficult; catalog + builder are in place for when a test strategy is decided.
- **`checks`/`VALIDATION_FAILED`** — per spec Conformance Map.
- **Out-of-chat slot/overlay placement** — per spec Conformance Map.
- **Local/custom functions** — per spec Conformance Map.
- **Theming wire schema** — per spec Conformance Map.
- **`@pidroid/widgets` package** — per spec Conformance Map.
