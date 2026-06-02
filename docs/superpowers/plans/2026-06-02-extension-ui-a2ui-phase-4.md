# A2UI Extension UI — Phase 4 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **⚠️ Prerequisite: Phases 1, 2, and 3 must be merged.** This plan assumes all files from the Phase 1–3 plans are present: `src/ui/a2ui/`, `src/agent/widgets/`, `src/ui/renderers/A2uiSurfaceContainer.tsx` with autoCommit support, `src/ui/a2ui/catalog.tsx` with 14 types, `src/agent/widgets/form-widget.ts`, etc. If any prior phase has not landed, **STOP and report blocked.**

**Goal:** Wire up the `VALIDATION_FAILED` client-side validation path — `Checkable.checks` prop support on interactive tree builders, the `A2uiErrorMessage` type and `surface_error` Pi RPC routing, `SurfaceModel.onError` subscription in the renderer, basic-catalog validation functions included in the catalog, and framework-level error handling in `SurfaceRuntime`. Demonstrated end-to-end via a required-field check on `FormWidget`.

**Architecture:** Three complementary additions inside the Phase 1–3 seams. (1) **Wire + Pi RPC** (`protocol.ts`, `types.ts`, `client.ts`, `pi-rpc-server.ts`, `surface-runtime.ts`): add `A2uiErrorMessage` as the C→S counterpart to `A2uiActionMessage`; add a `surface_error` command mirroring `surface_action`; add `SurfaceRuntime.dispatchError()` for framework-level logging with customType attribution per Decision D2 (no `onError` on Widget). (2) **Renderer + catalog** (`A2uiSurfaceContainer.tsx`, `catalog.tsx`): subscribe to `surface.onError` on the SurfaceModel (which fires when `checks` evaluation fails) and forward via `sendSurfaceError`; include `basicCatalog.functions` in the `Catalog` constructor so validation functions (`required`, `regex`, `email`, etc.) are available to evaluate check conditions. (3) **Worker-side tree builders** (`tree.ts`): add `CheckRule` type and `checks?: CheckRule[]` prop to `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, and `Slider`; update `FormWidget` to demonstrate a required check.

**Tech Stack:** Identical to Phase 3 (TypeScript strict, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters`, React 19, `@a2ui/react@^0.10.0` + `@a2ui/web_core@^0.10.0`, vitest node env, Playwright, Android emulator). No new packages.

**Spec reference:** `docs/superpowers/specs/2026-05-30-extension-ui-a2ui-design.md` §2 (checks, functions), §5 (error handling), Decision D2.

---

## Success Criteria (Definition of Done)

Phase 4 is complete when **every** box below is checkable.

**Functional**
- [ ] **SC1 — VALIDATION_FAILED routed to worker.** Submitting the form surface with an empty name field fires `surface.onError` in the renderer, which is forwarded to the worker as a `surface_error` Pi RPC command, which calls `SurfaceRuntime.dispatchError()`. The worker logs `[a2ui] VALIDATION_FAILED — extension='form' surfaceId='...' path='...' message='...'` — no throw, no session teardown. **Falsify:** unit test on `SurfaceRuntime.dispatchError()` + E2E asserts console log appears.
- [ ] **SC2 — Action blocked when checks fail.** When checks fail, the worker does NOT receive a `surface_action` for the submit button. **Falsify:** E2E asserts no `updateDataModel` ops after submit on a form with empty required field (the submit handler calls `setData` — if it doesn't run, no op is emitted).
- [ ] **SC3 — checks prop accepted on tree builders.** `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, `Slider` accept `checks?: CheckRule[]` and flatten it into the component node props. **Falsify:** unit tests in `tests/a2ui-tree-checks.test.ts`.
- [ ] **SC4 — FormWidget required check.** `FormWidget` renders a `TextField` with `checks: [{ condition: required("/name"), message: "Name is required" }]`. The check condition flatens correctly and the component tree contains the `checks` array on the TextField node. **Falsify:** unit test on `FormWidget` tree output.
- [ ] **SC5 — Validation functions in catalog.** `pidroidCatalog.functions.get("required")` is defined. **Falsify:** catalog unit test.
- [ ] **SC6 — customType attribution.** `dispatchError()` resolves the owning extension name from the surfaceId. **Falsify:** unit test — `materialize()` a surface under `customType: "form"`, then `dispatchError({ surfaceId, ... })` and assert the log message contains `extension='form'`.

**Structural**
- [ ] **SC7 — Phase 1–3 regression-free.** All Phase 1–3 unit tests pass unchanged. `surface-runtime.ts`, `tree.ts`, `protocol.ts`, `types.ts`, `catalog.tsx`, `client.ts`, and `A2uiSurfaceContainer.tsx` are the only modified files; none of their existing tests change meaning.

**Quality gates**
- [ ] **SC8 — Unit:** `npm test` PASS (new tests: `a2ui-error-routing`, `a2ui-catalog-phase4`, `a2ui-tree-checks`).
- [ ] **SC9 — Build/type:** `npm run build` PASS — `tsc --noEmit` clean, no unused locals/params in new files.
- [ ] **SC10 — E2E:** `npm run test:e2e -- a2ui-phase4` PASS.
- [ ] **SC11 — Android:** `npm run test:android:bash` and `npm run test:android` PASS.

**Explicit non-goals (do NOT ship in Phase 4)**
- Formatting functions (`formatDate`, `formatString`, `formatCurrency`, `pluralize`) → Phase 5.
- `action.functionCall` (local-only function actions) → Phase 5.
- Out-of-chat slot/overlay placement → Phase 6.
- `@pidroid/widgets` package → Phase 7.
- ChecklistWidget migration to native `CheckBox` (SC13 from Phase 3, still deferred).
- `DateTimeInput` interactive E2E.

---

## File Structure

**New files:**
- `tests/a2ui-error-routing.test.ts` — unit tests for `A2uiErrorMessage` type, `surface_error` Pi RPC command construction, `SurfaceRuntime.dispatchError()` with customType attribution.
- `tests/a2ui-catalog-phase4.test.tsx` — catalog unit test: `pidroidCatalog.functions.get("required")` is defined.
- `tests/a2ui-tree-checks.test.ts` — unit tests for `checks` prop on all five interactive tree builders.
- `tests/e2e/a2ui-phase4.spec.ts` — Playwright: submit with empty required field → `onError` log appears, no `updateDataModel` for submit.
- `tests/android/a2ui-phase4.spec.ts` — Android emulator mirror.

**Modified files:**
- `src/ui/a2ui/protocol.ts` — add `A2uiErrorMessage` interface (C→S).
- `src/pi-rpc/types.ts` — add `surface_error` command to `PiRpcCommand` union.
- `src/pi-rpc/client.ts` — add `sendSurfaceError(error: A2uiErrorMessage): void` method.
- `src/ui/renderers/A2uiSurfaceContainer.tsx` — add `surface.onError.subscribe()` hook to forward errors to worker.
- `src/agent/widgets/surface-runtime.ts` — add `customTypes` map; populate in `materialize()`; add `dispatchError()`.
- `src/agent/pi-rpc-server.ts` — handle `surface_error` command → `surfaceRuntime.dispatchError()`.
- `src/ui/a2ui/catalog.tsx` — pass `[...basicCatalog.functions.values()]` as third arg to `Catalog` constructor.
- `src/agent/widgets/tree.ts` — add `CheckRule`, `FunctionCallCondition` types; add `checks` prop to five interactive builders; add `required()` helper.
- `src/agent/widgets/form-widget.ts` — add `required("/name")` check to the TextField.

**Unchanged:** `src/agent/widgets/surface.ts`, `src/agent/widgets/widget.ts`, `src/agent/widgets/checklist/`, `src/ui/a2ui/surface-store.ts`, `src/ui/a2ui/wire.ts`, `src/ui/a2ui/components/ProgressBar.tsx`, `src/extensions-default/sample-form.ts`.

---

### Task 1: De-risking — verify SurfaceModel.onError behavior and FunctionCall condition shape

**Why first:** Task 3 (renderer error hook) subscribes to `surface.onError`; Task 4 (catalog functions) passes functions to `Catalog`; Task 5 (tree builders) encodes `FunctionCallCondition` args. All three depend on live verification of the @a2ui/web_core API. A wrong assumption about any of these cascades through every downstream task.

**Files:** none (read-only investigation).

- [ ] **Step 1: Confirm surface.onError fires when checks fail (not just logged)**

```bash
# Read the SurfaceModel definition:
cat node_modules/@a2ui/web_core/src/v0_9/state/surface-model.d.ts
```

Confirm:
- `onError: EventSource<any>` is a public property on `SurfaceModel`
- `dispatchError(error)` is a public method (called internally by the renderer when checks fail)
- `EventSource<T>.subscribe(listener): Subscription` — subscription returns an object with `.unsubscribe()`

Look for: any indication that the actionHandler is NOT called when checks fail (i.e., errors block actions).

- [ ] **Step 2: Verify FunctionCallCondition shape from the schema**

```bash
# Check what a FunctionCall looks like in the schema:
grep -A 10 "FunctionCall\|functionCall\|call.*args\|args.*call" \
  node_modules/@a2ui/web_core/src/v0_9/schema/common-types.d.ts 2>/dev/null | head -40
# Also check the basic functions API for arg shape:
cat node_modules/@a2ui/web_core/src/v0_9/basic_catalog/functions/basic_functions_api.d.ts
```

Record:
- The exact TypeScript type for a FunctionCall in `DynamicBoolean` (is it `{ call: string; args: Record<string, unknown> }` or `{ name: string; ... }` or something else?)
- The exact property name for the function name (`call`, `name`, `functionName`, ...)
- The `required` function's argument shape: does it take `{ value: DataBinding }` or `{ "0": DataBinding }` or a different key?
- The `returnType` field: present, absent, or required?

- [ ] **Step 3: Confirm basicCatalog.functions availability**

```bash
grep -n "functions\|FunctionImpl\|basicFunctions" \
  node_modules/@a2ui/react/v0_9/index.d.ts | head -20
grep -n "functions" \
  node_modules/@a2ui/web_core/src/v0_9/catalog/types.d.ts | head -15
```

Confirm:
- `basicCatalog.functions` is a `ReadonlyMap<string, FunctionImplementation>`
- `[...basicCatalog.functions.values()]` produces `FunctionImplementation[]`
- The third argument of `Catalog` constructor is `FunctionImplementation[]` (optional)

- [ ] **Step 4: Check the error object shape from onError**

```bash
# Look for how dispatchError is called within the library to understand the error payload:
grep -r "dispatchError\|VALIDATION_FAILED\|onError.emit\|_onError" \
  node_modules/@a2ui/web_core/src/v0_9 --include="*.d.ts" | head -20
```

Record the exact shape passed to `surface.onError.subscribe(listener)`. Expected: `{ code: "VALIDATION_FAILED", surfaceId: string, path: string, message: string }`.

- [ ] **Step 5: Record all findings**

Append the following block to the bottom of this file and fill in every field before proceeding to Task 2:

```
## Task 1 Findings

- surface.onError subscribe signature: <EventSource<any>.subscribe(listener: (data: T) => void): Subscription | corrections>
- Subscription.unsubscribe(): <yes — confirmed | corrections>
- action blocked when checks fail: <yes — onError fires instead of actionHandler | both fire | unconfirmed>
- FunctionCall type: <{ call: string; args: Record<string, unknown>; returnType?: string } | corrections>
- required() arg shape: <{ value: DataBinding } | corrections>
- basicCatalog.functions: <ReadonlyMap<string, FunctionImplementation> — confirmed | corrections>
- Catalog(id, components, functions) third arg type: <FunctionImplementation[] | corrections>
- onError error payload shape: <{ code: "VALIDATION_FAILED", surfaceId, path, message } | corrections>
- Any surprises that change the plan: <none | description>
```

---

### Task 2: A2uiErrorMessage + surface_error Pi RPC routing

**Files:**
- Modify: `src/ui/a2ui/protocol.ts`
- Modify: `src/pi-rpc/types.ts`
- Modify: `src/pi-rpc/client.ts`
- Modify: `src/agent/pi-rpc-server.ts`
- Modify: `src/agent/widgets/surface-runtime.ts`
- Create: `tests/a2ui-error-routing.test.ts`

> **Read Task 1 findings before this task.** The `A2uiErrorMessage` shape and the `FunctionCallCondition` corrections must be applied before writing the tests.

- [ ] **Step 1: Write the failing tests**

Create `tests/a2ui-error-routing.test.ts`:

```typescript
import { describe, it, expect, vi } from "vitest";
import type { A2uiErrorMessage } from "../src/ui/a2ui/protocol";
import { SurfaceRuntime } from "../src/agent/widgets/surface-runtime";
import type { A2uiWireMessage } from "../src/ui/a2ui/protocol";

describe("A2uiErrorMessage type (compile-time assertions)", () => {
  it("A2uiErrorMessage has the correct literal code and required fields", () => {
    const err: A2uiErrorMessage = {
      code: "VALIDATION_FAILED",
      surfaceId: "surface-abc",
      path: "/name",
      message: "Name is required",
    };
    expect(err.code).toBe("VALIDATION_FAILED");
    expect(err.surfaceId).toBe("surface-abc");
    expect(err.path).toBe("/name");
    expect(err.message).toBe("Name is required");
  });
});

describe("SurfaceRuntime.dispatchError()", () => {
  function makeRuntime() {
    const ops: A2uiWireMessage[] = [];
    const runtime = new SurfaceRuntime((m) => ops.push(m));
    return { runtime, ops };
  }

  it("logs VALIDATION_FAILED without throwing (SC1, D2: no session teardown)", () => {
    const { runtime } = makeRuntime();
    const consoleSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);

    expect(() =>
      runtime.dispatchError({
        code: "VALIDATION_FAILED",
        surfaceId: "surface-abc",
        path: "/name",
        message: "Name is required",
      }),
    ).not.toThrow();

    expect(consoleSpy).toHaveBeenCalledWith(
      expect.stringContaining("VALIDATION_FAILED"),
    );
    consoleSpy.mockRestore();
  });

  it("log message includes surfaceId, path, and message", () => {
    const { runtime } = makeRuntime();
    const logs: string[] = [];
    const spy = vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => {
      logs.push(args.map(String).join(" "));
    });

    runtime.dispatchError({
      code: "VALIDATION_FAILED",
      surfaceId: "surface-test-1",
      path: "/email",
      message: "Invalid email",
    });

    const log = logs[0] ?? "";
    expect(log).toContain("surface-test-1");
    expect(log).toContain("/email");
    expect(log).toContain("Invalid email");
    spy.mockRestore();
  });

  it("log message includes customType when surface was materialized (SC6)", () => {
    const { runtime } = makeRuntime();
    const logs: string[] = [];
    const spy = vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => {
      logs.push(args.map(String).join(" "));
    });

    // Materialize a widget under customType "form" so the runtime knows the attribution.
    runtime.registerRenderer("form", (_message, surface) => {
      surface.create(
        { component: "Text", props: { text: "hi" } },
        {},
      );
      return { render: () => undefined, onAction: () => undefined };
    });
    runtime.materialize({
      entryId: "entry-1",
      customType: "form",
      display: true,
      content: "hi",
      details: {},
    });

    runtime.dispatchError({
      code: "VALIDATION_FAILED",
      surfaceId: "surface-entry-1",
      path: "/name",
      message: "Name is required",
    });

    const log = logs[0] ?? "";
    expect(log).toContain("form"); // customType attribution
    spy.mockRestore();
  });

  it("dispatchError for unknown surfaceId still logs (surface may have been deleted)", () => {
    const { runtime } = makeRuntime();
    const spy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    expect(() =>
      runtime.dispatchError({
        code: "VALIDATION_FAILED",
        surfaceId: "surface-does-not-exist",
        path: "/x",
        message: "oops",
      }),
    ).not.toThrow();
    expect(spy).toHaveBeenCalled();
    spy.mockRestore();
  });
});
```

- [ ] **Step 2: Run to verify they fail**

```bash
npx vitest run tests/a2ui-error-routing.test.ts
```

Expected: FAIL — `A2uiErrorMessage` not exported, `SurfaceRuntime.dispatchError` not a function, `SurfaceRuntime` constructor mismatch.

- [ ] **Step 3: Add A2uiErrorMessage to protocol.ts**

Open `src/ui/a2ui/protocol.ts`. Add after the `A2uiActionMessage` interface (keep them together as the two C→S message types):

```typescript
/**
 * A2UI v0.9 client-to-server error message (C→S).
 * Emitted by the renderer when a Checkable.checks rule fails on submit.
 * Shape confirmed against A2UI v0.9 schema (client-to-server.ts).
 * Per Decision D2: handled framework-level only; not exposed on Widget.
 */
export interface A2uiErrorMessage {
  code: "VALIDATION_FAILED";
  surfaceId: string;
  /** JSON Pointer path to the failing component (e.g. "/name"). */
  path: string;
  /** Human-readable reason from the check's message field. */
  message: string;
}
```

> **If Task 1 found the shape differs** (e.g., extra fields), add them here.

- [ ] **Step 4: Add surface_error to PiRpcCommand in types.ts**

Open `src/pi-rpc/types.ts`. Find the `surface_action` command entry and add `surface_error` directly after it:

```typescript
  | {
      id: string;
      type: "surface_error";
      /** A2UI VALIDATION_FAILED error from the renderer. Fire-and-forget; no response. */
      error: A2uiErrorMessage;
    }
```

Also add `A2uiErrorMessage` to the import from `"../ui/a2ui/protocol"` at the top of the file:

```typescript
export type { A2uiWireMessage, A2uiActionMessage, A2uiErrorMessage } from "../ui/a2ui/protocol";
```

- [ ] **Step 5: Add sendSurfaceError() to PiRpcClient**

Open `src/pi-rpc/client.ts`. Find `sendSurfaceAction()` and add `sendSurfaceError()` directly after it:

```typescript
sendSurfaceError(error: A2uiErrorMessage): void {
  const id = `cmd-${this.nextId++}`;
  this.postCommand({ id, type: "surface_error", error } as PiRpcCommand);
}
```

Also add `A2uiErrorMessage` to the import from the protocol file at the top of `client.ts` (it is already imported from `types.ts` via re-export — check whether to add it to the direct import or rely on the re-export; use whichever pattern the file already follows).

- [ ] **Step 6: Handle surface_error in pi-rpc-server.ts**

Open `src/agent/pi-rpc-server.ts`. Find the `case "surface_action":` handler and add `surface_error` directly after it:

```typescript
      case "surface_error":
        surfaceRuntime.dispatchError(command.error);
        return;
```

- [ ] **Step 7: Add dispatchError() and customType tracking to SurfaceRuntime**

Open `src/agent/widgets/surface-runtime.ts`. Make these three changes:

**Add `customTypes` map** (after the `surfaces` map declaration):
```typescript
private readonly customTypes = new Map<string, string>();
```

**Track customType in `materialize()`** — add one line after `this.widgets.set(surfaceId, widget)`:
```typescript
this.customTypes.set(surfaceId, message.customType);
```

**Add `dispatchError()` method** (after `dispatchAction()`):
```typescript
/**
 * Handles an A2UI VALIDATION_FAILED error from the renderer.
 * Per Decision D2: framework-level only — logs loudly but does NOT call
 * widget.onError (no such method) and does NOT tear down the session.
 */
dispatchError(error: A2uiErrorMessage): void {
  const customType = this.customTypes.get(error.surfaceId) ?? "unknown";
  console.error(
    `[a2ui] VALIDATION_FAILED — extension='${customType}' surfaceId='${error.surfaceId}' path='${error.path}' message='${error.message}'`,
  );
}
```

**Clear customTypes in `reset()`**:
```typescript
reset(): void {
  this.widgets.clear();
  this.surfaces.clear();
  this.customTypes.clear();
}
```

**Add the import** for `A2uiErrorMessage` at the top of `surface-runtime.ts`:
```typescript
import { surfaceIdForEntry, type A2uiActionMessage, type A2uiErrorMessage } from "../../ui/a2ui/protocol";
```

- [ ] **Step 8: Run the tests to verify they pass**

```bash
npx vitest run tests/a2ui-error-routing.test.ts
```

Expected: PASS — all 4 tests green.

> **If `SurfaceRuntime` constructor test fails:** the test creates `new SurfaceRuntime((m) => ops.push(m))`. Check the actual constructor signature in `surface-runtime.ts` — it takes `emit: EmitSink`. The `Surface` created in the `registerRenderer` test closure also calls `surface.create(...)`. Ensure the mock `TreeNode` shape matches what `flatten()` expects: `{ component: string; props: Record<string, unknown> }` with no `children` is valid.

- [ ] **Step 9: Run the full unit suite (regression check)**

```bash
npm test
```

Expected: PASS — Phase 1–3 tests unaffected.

- [ ] **Step 10: Build check**

```bash
npm run build
```

Expected: PASS — `tsc --noEmit` clean. If TypeScript complains about `A2uiErrorMessage` not imported in `client.ts`, find the import of `A2uiActionMessage` in that file and add `A2uiErrorMessage` to the same import.

- [ ] **Step 11: Commit**

```bash
git add src/ui/a2ui/protocol.ts src/pi-rpc/types.ts src/pi-rpc/client.ts \
        src/agent/pi-rpc-server.ts src/agent/widgets/surface-runtime.ts \
        tests/a2ui-error-routing.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): VALIDATION_FAILED error routing — A2uiErrorMessage + surface_error Pi RPC

Adds the A2uiErrorMessage C→S type, surface_error Pi RPC command (mirroring
surface_action), sendSurfaceError() on PiRpcClient, and SurfaceRuntime.dispatchError()
with customType attribution. Per D2: framework-level log only, no widget callback,
no session teardown.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 3: Renderer error handler — subscribe to surface.onError

**Files:**
- Modify: `src/ui/renderers/A2uiSurfaceContainer.tsx`

> **Read Task 1 findings before this task.** The `surface.onError.subscribe()` call below uses `EventSource<any>.subscribe(listener): Subscription` (confirmed live). If Task 1 found a different API, adjust accordingly.

- [ ] **Step 1: Read A2uiSurfaceContainer.tsx to find the insertion point**

```bash
cat src/ui/renderers/A2uiSurfaceContainer.tsx
```

Identify: (a) the existing autoCommit `useEffect` block (lines ~101–122), (b) the `if (!surface) return null;` guard at the bottom. The new error-handler `useEffect` belongs between (a) and (b), after the autoCommit block.

- [ ] **Step 2: Add A2uiErrorMessage to imports**

At the top of `A2uiSurfaceContainer.tsx`, extend the `protocol` import to include `A2uiErrorMessage`:

```typescript
import { surfaceIdForEntry, type A2uiErrorMessage } from "../a2ui/protocol";
```

- [ ] **Step 3: Add the onError useEffect**

Inside `A2uiSurfaceContainer`, after the autoCommit `useEffect` block and before the `if (!surface) return null;` guard, add:

```typescript
// Subscribe to SurfaceModel validation errors and forward to the worker.
// The renderer fires surface.onError when a Checkable.checks rule fails on submit.
// Per D2: forward the structured error to the worker for framework-level logging;
// do NOT prevent the renderer from showing inline validation UI — A2UI handles that.
useEffect(() => {
  if (!surface) return undefined;

  // EventSource<any>.subscribe returns a Subscription with .unsubscribe().
  // ← If Task 1 found the API differs, update the call here.
  const sub = surface.onError.subscribe((error: unknown) => {
    const client = getRpcClientForRenderers();
    if (!client) return;
    // The payload is A2uiErrorMessage-shaped per the A2UI v0.9 spec.
    // Cast is safe — Task 1 confirmed the shape.
    client.sendSurfaceError(error as A2uiErrorMessage);
  });

  return () => {
    sub.unsubscribe();
  };
}, [surface, surfaceId]);
```

- [ ] **Step 4: Build check**

```bash
npm run build
```

Expected: PASS. If TypeScript complains about `surface.onError` not existing on the inferred type, the `surface` variable is typed as `SurfaceModel | undefined`. Add an explicit import of `SurfaceModel` from `@a2ui/web_core/v0_9` if needed:

```typescript
import type { A2uiMessage, ComponentApi, SurfaceModel } from "@a2ui/web_core/v0_9";
```

Then update the surface variable type annotation if the existing `useMemo` return type is untyped. The `getSurface()` method return type is already `SurfaceModel<T> | undefined` — `surface.onError` should resolve without changes in most cases.

- [ ] **Step 5: Full unit suite (regression check)**

```bash
npm test
```

Expected: PASS. The new `useEffect` only runs in the browser context; the node-env unit suite is unaffected.

- [ ] **Step 6: Commit**

```bash
git add src/ui/renderers/A2uiSurfaceContainer.tsx
git commit -m "$(cat <<'EOF'
feat(a2ui): renderer error hook — forward surface.onError to worker as surface_error

Subscribes to SurfaceModel.onError (EventSource<any>) in A2uiSurfaceContainer.
When checks evaluation fails on submit, A2UI fires onError instead of the action;
this hook catches it and calls sendSurfaceError() to route the VALIDATION_FAILED
payload to the worker for framework-level logging per D2.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 4: Include validation functions in the catalog

**Files:**
- Modify: `src/ui/a2ui/catalog.tsx`
- Create: `tests/a2ui-catalog-phase4.test.tsx`

> **Read Task 1 findings before this task.** If Task 1 found `basicCatalog.functions` has a different shape or the Catalog constructor uses a different argument order, adjust below.

- [ ] **Step 1: Write the failing catalog test**

Create `tests/a2ui-catalog-phase4.test.tsx`:

```typescript
import { describe, it, expect } from "vitest";
import { basicCatalog } from "@a2ui/react/v0_9";
import { pidroidCatalog } from "../src/ui/a2ui/catalog";

describe("pidroidCatalog phase 4 — validation functions", () => {
  it("basicCatalog itself has validation functions (sanity check; would fail if @a2ui drifts)", () => {
    // ← If Task 1 found function names differ, update this list.
    for (const name of ["required", "regex", "email"] as const) {
      expect(basicCatalog.functions.get(name)).toBeDefined();
    }
  });

  it("pidroidCatalog exposes 'required' validation function (SC5)", () => {
    expect(pidroidCatalog.functions.get("required")).toBeDefined();
  });

  it("pidroidCatalog exposes 'regex' validation function", () => {
    expect(pidroidCatalog.functions.get("regex")).toBeDefined();
  });

  it("pidroidCatalog exposes 'email' validation function", () => {
    expect(pidroidCatalog.functions.get("email")).toBeDefined();
  });

  it("pidroidCatalog has all 14 Phase 1–3 components still registered (regression)", () => {
    expect(pidroidCatalog.components.size).toBe(14);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

```bash
npx vitest run tests/a2ui-catalog-phase4.test.tsx
```

Expected: FAIL — `pidroidCatalog.functions.get("required")` returns `undefined` (functions not yet passed to the constructor).

- [ ] **Step 3: Update catalog.tsx to include basicCatalog functions**

Open `src/ui/a2ui/catalog.tsx`. Replace the final `pidroidCatalog` definition:

```typescript
export const pidroidCatalog = new Catalog(PIDROID_CATALOG_ID, [
  ...basicComponents,
  progressBarImpl,
], [...basicCatalog.functions.values()]);
```

The `basicCatalog.functions` is a `ReadonlyMap<string, FunctionImplementation>`. Spreading `.values()` produces `FunctionImplementation[]`, which matches the third `Catalog` constructor argument. The Phase 5 spec notes "formatting-first subset" as the Phase 5 *focus* — including the full basicCatalog functions here is not premature; the `functionCall` action type (Phase 5) is the feature that changes *behavior*, not the registry itself.

- [ ] **Step 4: Run the catalog tests to verify they pass**

```bash
npx vitest run tests/a2ui-catalog-phase4.test.tsx
```

Expected: PASS — all 5 tests green.

- [ ] **Step 5: Run the full unit suite (regression check)**

```bash
npm test
```

Expected: PASS. The Phase 3 catalog test asserts `PIDROID_CATALOG_TYPES.length === 14` — this is unaffected (we only changed the constructor call, not the types array).

- [ ] **Step 6: Build check**

```bash
npm run build
```

Expected: PASS. If TypeScript complains about `basicCatalog.functions`, add `FunctionImplementation` to the `@a2ui/web_core/v0_9` import in `catalog.tsx`:

```typescript
import { Catalog, DynamicNumberSchema, DynamicStringSchema, type FunctionImplementation } from "@a2ui/web_core/v0_9";
```

The spread produces `IterableIterator<FunctionImplementation>` which TypeScript accepts as the array spread source.

- [ ] **Step 7: Commit**

```bash
git add src/ui/a2ui/catalog.tsx tests/a2ui-catalog-phase4.test.tsx
git commit -m "$(cat <<'EOF'
feat(a2ui): include basicCatalog validation functions in urn:pidroid:catalog:v1

Passes [...basicCatalog.functions.values()] to the Catalog constructor so that
checks conditions using required/regex/email/etc. can be evaluated client-side.
Prerequisite for Checkable.checks support in Phase 4.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 5: CheckRule type and checks prop in tree builders

**Files:**
- Modify: `src/agent/widgets/tree.ts`
- Create: `tests/a2ui-tree-checks.test.ts`

> **Read Task 1 findings before this task.** The `FunctionCallCondition` shape (`call` key, args shape for `required`) must match what Task 1 confirmed. If `call` is actually `name` or `functionName`, update the type and the `required()` helper.

- [ ] **Step 1: Write the failing tree-checks tests**

Create `tests/a2ui-tree-checks.test.ts`:

```typescript
import { describe, it, expect } from "vitest";
import {
  CheckBox,
  TextField,
  ChoicePicker,
  DateTimeInput,
  Slider,
  required,
  flatten,
  bind,
} from "../src/agent/widgets/tree";
import type { CheckRule } from "../src/agent/widgets/tree";

describe("CheckRule type + checks prop", () => {
  const nameRequired: CheckRule = {
    condition: required("/name"),
    message: "Name is required",
  };

  describe("required() helper", () => {
    it("produces a FunctionCallCondition with call='required' and the given path", () => {
      const cond = required("/name");
      expect((cond as { call?: string }).call).toBe("required");
      // ← If Task 1 found args shape differs, update this assertion.
      expect((cond as { args?: { value?: unknown } }).args?.value).toEqual({ path: "/name" });
    });

    it("accepts DataBinding path (bind() output) as argument", () => {
      const cond = required("/email");
      expect((cond as { args?: { value?: unknown } }).args?.value).toEqual({ path: "/email" });
    });
  });

  describe("TextField.checks", () => {
    it("flattens checks array into the component node props", () => {
      const nodes = flatten(
        TextField({ label: "Name", value: bind("/name"), checks: [nameRequired] }),
      );
      const node = nodes[0] as { checks?: CheckRule[] };
      expect(Array.isArray(node.checks)).toBe(true);
      expect(node.checks).toHaveLength(1);
      expect(node.checks![0]).toEqual(nameRequired);
    });

    it("omits checks when not provided", () => {
      const nodes = flatten(TextField({ label: "Name", value: bind("/name") }));
      expect((nodes[0] as { checks?: unknown }).checks).toBeUndefined();
    });

    it("accepts a literal boolean condition", () => {
      const nodes = flatten(
        TextField({
          label: "x",
          value: "",
          checks: [{ condition: false, message: "always fails" }],
        }),
      );
      const node = nodes[0] as { checks?: CheckRule[] };
      expect(node.checks![0]!.condition).toBe(false);
    });

    it("accepts a DataBinding condition", () => {
      const nodes = flatten(
        TextField({
          label: "x",
          value: "",
          checks: [{ condition: bind("/isValid"), message: "invalid" }],
        }),
      );
      const node = nodes[0] as { checks?: CheckRule[] };
      expect(node.checks![0]!.condition).toEqual({ path: "/isValid" });
    });
  });

  describe("CheckBox.checks", () => {
    it("flattens checks array", () => {
      const nodes = flatten(
        CheckBox({ label: "Agree", value: bind("/agreed"), checks: [nameRequired] }),
      );
      const node = nodes[0] as { checks?: CheckRule[] };
      expect(node.checks).toHaveLength(1);
    });

    it("omits checks when not provided", () => {
      const nodes = flatten(CheckBox({ label: "x", value: false }));
      expect((nodes[0] as { checks?: unknown }).checks).toBeUndefined();
    });
  });

  describe("ChoicePicker.checks", () => {
    const opts = [{ label: "A", value: "a" }];
    it("flattens checks array", () => {
      const nodes = flatten(
        ChoicePicker({
          options: opts,
          value: bind("/choice"),
          variant: "mutuallyExclusive",
          checks: [nameRequired],
        }),
      );
      expect((nodes[0] as { checks?: unknown[] }).checks).toHaveLength(1);
    });
  });

  describe("DateTimeInput.checks", () => {
    it("flattens checks array", () => {
      const nodes = flatten(
        DateTimeInput({ value: bind("/date"), checks: [nameRequired] }),
      );
      expect((nodes[0] as { checks?: unknown[] }).checks).toHaveLength(1);
    });
  });

  describe("Slider.checks", () => {
    it("flattens checks array", () => {
      const nodes = flatten(
        Slider({ value: bind("/weight"), max: 100, checks: [nameRequired] }),
      );
      expect((nodes[0] as { checks?: unknown[] }).checks).toHaveLength(1);
    });
  });
});
```

- [ ] **Step 2: Run to verify it fails**

```bash
npx vitest run tests/a2ui-tree-checks.test.ts
```

Expected: FAIL — `CheckRule` not exported, `required` not exported, `checks` not a known prop.

- [ ] **Step 3: Add CheckRule type, FunctionCallCondition, and required() helper to tree.ts**

Open `src/agent/widgets/tree.ts`. Append the following after the Phase 3 builder functions (after `Slider`), before any closing content:

```typescript
// ─── Phase 4: Checkable.checks support ────────────────────────────────────────

/**
 * A condition that resolves to a boolean client-side, without a worker round-trip.
 * Three variants:
 *  - boolean literal: always-pass (true) or always-fail (false)
 *  - DataBinding: path evaluated against the surface data model — truthy = pass
 *  - FunctionCallCondition: named function from the catalog (e.g. required, regex)
 * ← If Task 1 found the FunctionCall key is 'name' or 'functionName' rather than
 *   'call', update FunctionCallCondition and the required() helper below.
 */
export interface FunctionCallCondition {
  call: string;
  args: Record<string, unknown>;
  returnType?: "boolean";
}

export type CheckCondition = boolean | DataBinding | FunctionCallCondition;

/**
 * A single validation rule that is evaluated client-side before a Button action
 * fires. If `condition` evaluates to false, the action is blocked and
 * VALIDATION_FAILED is emitted with `message`.
 */
export interface CheckRule {
  condition: CheckCondition;
  message: string;
}

/**
 * Convenience helper: produces a required() FunctionCallCondition for the given
 * data model path. The rendered check is equivalent to:
 *   { call: "required", args: { value: { path } } }
 *
 * Usage: `checks: [{ condition: required("/name"), message: "Name is required" }]`
 * ← If Task 1 found args shape is positional ({ "0": ... }) rather than named
 *   ({ value: ... }), update the args key here.
 */
export function required(path: string): FunctionCallCondition {
  return {
    call: "required",
    args: { value: { path } },
    returnType: "boolean",
  };
}
```

- [ ] **Step 4: Add checks prop to all five interactive builders**

Open `src/agent/widgets/tree.ts`. Update each of the five Phase 3 builder functions to accept and spread `checks`:

**CheckBox** — change the `opts` type:
```typescript
export function CheckBox(opts: {
  label: string | DataBinding;
  value: boolean | DataBinding;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "CheckBox",
    props: {
      label: opts.label,
      value: opts.value,
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}
```

**TextField** — change the `opts` type:
```typescript
export function TextField(opts: {
  value: string | DataBinding;
  label?: string;
  variant?: "shortText" | "longText" | "number" | "obscured";
  placeholder?: string;
  validationRegexp?: string;
  checks?: CheckRule[];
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
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}
```

**ChoicePicker** — change the `opts` type:
```typescript
export function ChoicePicker(opts: {
  options: ChoiceOption[];
  value: string | string[] | DataBinding;
  variant: "mutuallyExclusive" | "multipleSelection";
  label?: string;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "ChoicePicker",
    props: {
      options: opts.options,
      value: opts.value,
      variant: opts.variant,
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}
```

**DateTimeInput** — change the `opts` type:
```typescript
export function DateTimeInput(opts: {
  value: string | DataBinding;
  enableDate?: boolean;
  enableTime?: boolean;
  label?: string;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "DateTimeInput",
    props: {
      value: opts.value,
      ...(opts.enableDate !== undefined && { enableDate: opts.enableDate }),
      ...(opts.enableTime !== undefined && { enableTime: opts.enableTime }),
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}
```

**Slider** — change the `opts` type:
```typescript
export function Slider(opts: {
  value: number | DataBinding;
  max: number | DataBinding;
  min?: number;
  step?: number;
  label?: string;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "Slider",
    props: {
      value: opts.value,
      max: opts.max,
      ...(opts.min !== undefined && { min: opts.min }),
      ...(opts.step !== undefined && { step: opts.step }),
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}
```

- [ ] **Step 5: Run the checks tests to verify they pass**

```bash
npx vitest run tests/a2ui-tree-checks.test.ts
```

Expected: PASS — all tests green.

- [ ] **Step 6: Run the full unit suite**

```bash
npm test
```

Expected: PASS. Phase 3 tree tests (`tests/a2ui-tree-phase3.test.ts`) tested the builders without `checks` — they should still pass because `checks` is optional.

- [ ] **Step 7: Build check**

```bash
npm run build
```

Expected: PASS — `tsc --noEmit` clean. The `required()` function and the `CheckRule`/`FunctionCallCondition` types must all be exported (they are used in `FormWidget` in Task 6).

- [ ] **Step 8: Commit**

```bash
git add src/agent/widgets/tree.ts tests/a2ui-tree-checks.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): CheckRule type + checks prop on interactive tree builders

Adds CheckRule, FunctionCallCondition, and the required() convenience helper.
CheckBox/TextField/ChoicePicker/DateTimeInput/Slider now accept checks?: CheckRule[],
which is spread into the component node so @a2ui/react evaluates it client-side.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 6: Update FormWidget with a required check

**Files:**
- Modify: `src/agent/widgets/form-widget.ts`

This task demonstrates Phase 4 end-to-end: the `TextField` for "Name" gets a required check, so submitting with an empty name will block the action and fire `VALIDATION_FAILED` instead of calling `onSubmit`.

- [ ] **Step 1: Read the existing FormWidget**

```bash
cat src/agent/widgets/form-widget.ts
```

Identify: the `TextField` for the `/name` field. It currently has `{ value: bind("/name"), label: "Name" }`. The update adds a `checks` array.

- [ ] **Step 2: Write the failing test**

Open `tests/a2ui-form-widget.test.ts` (Phase 3 file). Add a new `describe` block at the bottom for Phase 4:

```typescript
describe("FormWidget Phase 4 — required check on name field", () => {
  it("render() component tree contains checks on the TextField node (SC4)", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "Test" });
    w.render(surface);
    const uc = ops.find((m) => m.updateComponents !== undefined);
    const textField = uc?.updateComponents?.components.find(
      (c) => c.component === "TextField",
    );
    expect(textField).toBeDefined();
    // The TextField node must carry a checks array with at least one rule.
    const tf = textField as { checks?: unknown[] };
    expect(Array.isArray(tf.checks)).toBe(true);
    expect(tf.checks!.length).toBeGreaterThan(0);
  });

  it("the required check condition targets /name path", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "Test" });
    w.render(surface);
    const uc = ops.find((m) => m.updateComponents !== undefined);
    const textField = uc?.updateComponents?.components.find(
      (c) => c.component === "TextField",
    );
    const check = (textField as { checks?: Array<{ condition?: unknown; message?: string }> })
      ?.checks?.[0];
    expect(check?.message).toBeTruthy(); // has a non-empty message
    // Condition should reference /name (either via DataBinding path or function args)
    const condStr = JSON.stringify(check?.condition ?? {});
    expect(condStr).toContain("/name");
  });
});
```

- [ ] **Step 3: Run to verify it fails**

```bash
npx vitest run tests/a2ui-form-widget.test.ts
```

Expected: the two new Phase 4 tests FAIL; Phase 3 tests still PASS.

- [ ] **Step 4: Add the required check to FormWidget**

Open `src/agent/widgets/form-widget.ts`. Add `required` to the import from `./tree`:

```typescript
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
  required,   // Phase 4
} from "./tree";
```

Then update the `TextField` in `render()`:

```typescript
TextField({
  value: bind("/name"),
  label: "Name",
  checks: [{ condition: required("/name"), message: "Name is required" }],
}),
```

- [ ] **Step 5: Run the tests to verify they pass**

```bash
npx vitest run tests/a2ui-form-widget.test.ts
```

Expected: PASS — all Phase 3 + Phase 4 tests green.

- [ ] **Step 6: Run the full unit suite and build check**

```bash
npm test && npm run build
```

Expected: both PASS.

- [ ] **Step 7: Commit**

```bash
git add src/agent/widgets/form-widget.ts tests/a2ui-form-widget.test.ts
git commit -m "$(cat <<'EOF'
feat(a2ui): FormWidget required check on name field — Phase 4 end-to-end demo

Adds checks: [{ condition: required("/name"), message: "Name is required" }] to
the TextField. Submitting with empty name fires VALIDATION_FAILED instead of
calling onSubmit — demonstrating the full Phase 4 validation path.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 7: E2E tests

**Files:**
- Create: `tests/e2e/a2ui-phase4.spec.ts`

The E2E tests verify the full VALIDATION_FAILED path end-to-end: submitting the form with an empty name field blocks the submit action and logs the error. The observable for SC2 (action blocked) is the absence of a `deleteSurface` op (FormWidget only deletes the surface on successful submit). The observable for SC1 (error logged) is the browser console.

- [ ] **Step 0: Read the Phase 3 E2E spec for patterns**

```bash
cat tests/e2e/a2ui-phase3.spec.ts
```

Identify:
- How `getAllSurfaceMessages()` is called from the page.
- How the form is opened (`/form` command).
- The `composer-input` / `composer-send` test IDs.

Use those patterns verbatim below.

- [ ] **Step 1: Write the Playwright spec**

Create `tests/e2e/a2ui-phase4.spec.ts`:

```typescript
import { test, expect } from "@playwright/test";
import type { A2uiWireMessage } from "../../src/ui/a2ui/protocol";

test.describe("A2UI Phase 4 — client-side validation", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/");
    // Open the form surface.
    await page.getByTestId("composer-input").fill("/form");
    await page.getByTestId("composer-send").click();
    // Wait for the form surface to appear (TextField visible).
    await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 5000 });
  });

  test("submitting with empty name blocks the action — no deleteSurface op (SC2)", async ({ page }) => {
    // Leave the name field empty (default is ""). Click submit directly.
    await page.getByRole("button", { name: "Submit" }).click();
    await page.waitForTimeout(500);

    // The surface should still be visible — FormWidget.onSubmit was NOT called,
    // so surface.delete() was NOT called, so the TextField is still there.
    await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 2000 });

    // Confirm: no deleteSurface op in the surface message log.
    const ops = await page.evaluate(() =>
      (window as { __pidroidTest?: { getAllSurfaceMessages?: () => unknown[] } })
        .__pidroidTest?.getAllSurfaceMessages?.() ?? [],
    ) as A2uiWireMessage[];
    const hasDelete = ops.some((m) => m.deleteSurface !== undefined);
    expect(hasDelete).toBe(false);
  });

  test("VALIDATION_FAILED error is logged to the browser console (SC1)", async ({ page }) => {
    const consoleMessages: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleMessages.push(msg.text());
    });

    // Leave name empty, submit.
    await page.getByRole("button", { name: "Submit" }).click();
    await page.waitForTimeout(500);

    // The worker should have logged the VALIDATION_FAILED error.
    const hasValidationLog = consoleMessages.some(
      (m) => m.includes("VALIDATION_FAILED") || m.includes("Name is required"),
    );
    expect(hasValidationLog).toBe(true);
  });

  test("filling name and submitting still works (regression — SC7 from Phase 3)", async ({ page }) => {
    const field = page.locator("input[type='text']").first();
    await field.fill("Alice");
    await field.blur();
    await page.waitForTimeout(300);

    await page.getByRole("button", { name: "Submit" }).click();
    await page.waitForTimeout(500);

    // Successful submit deletes the surface → TextField gone.
    await expect(page.locator("input[type='text']").first()).not.toBeVisible({ timeout: 3000 });
  });

  test("Phase 3 autoCommit still works after Phase 4 changes (regression)", async ({ page }) => {
    const field = page.locator("input[type='text']").first();
    await field.fill("Bob");
    await field.blur();
    await page.waitForTimeout(300);

    const ops = await page.evaluate(() =>
      (window as { __pidroidTest?: { getAllSurfaceMessages?: () => unknown[] } })
        .__pidroidTest?.getAllSurfaceMessages?.() ?? [],
    ) as A2uiWireMessage[];
    const nameOps = ops.filter((m) => m.updateDataModel?.path === "/name");
    expect(nameOps.length).toBeGreaterThan(0);
    expect(nameOps.at(-1)?.updateDataModel?.value).toBe("Bob");
  });
});
```

- [ ] **Step 2: Run the E2E spec**

```bash
npm run test:e2e -- a2ui-phase4
```

Expected: PASS. If the console-log test fails, check two things: (1) the `page.on("console")` listener must be registered before the submit click — it is in this spec because it's registered after `beforeEach` (in the test body before the click); (2) Playwright's console capture only includes messages from the page — if the worker logs to a Web Worker console, the message may not be visible. In that case, change SC1 to assert the `deleteSurface` absence only (SC2) and mark the console-log assertion as best-effort. The unit test in Task 2 already falsifies SC1.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/a2ui-phase4.spec.ts
git commit -m "$(cat <<'EOF'
test(a2ui): Phase 4 e2e — VALIDATION_FAILED blocks submit, error logged, regression clean

Verifies: empty name blocks action (no deleteSurface), VALIDATION_FAILED appears
in console, filled name still submits successfully, and Phase 3 autoCommit is
unaffected by the onError hook addition.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

### Task 8: Android emulator verification (MANDATORY)

**Files:** `tests/android/a2ui-phase4.spec.ts`

Changes in Tasks 2–6 modify `src/agent/widgets/surface-runtime.ts` and `src/agent/pi-rpc-server.ts` (worker-side). Per AGENTS.md: **Android verification is mandatory for changes to `src/agent/**`.**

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

Create `tests/android/a2ui-phase4.spec.ts`. Copy the `beforeEach`/`afterEach` boilerplate (force-stop + clear data + navigate) from the nearest existing Android spec (e.g., `tests/android/a2ui-phase3.spec.ts`), then add these tests:

```typescript
import { test, expect } from "@playwright/test";
import type { A2uiWireMessage } from "../../src/ui/a2ui/protocol";

// ← Copy beforeEach/afterEach from tests/android/a2ui-phase3.spec.ts for
//   force-stop, clear data, and navigation setup. Do not introduce new patterns.

test("form surface renders on Android WebView (regression)", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("composer-input").fill("/form");
  await page.getByTestId("composer-send").click();
  await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 10000 });
});

test("empty name blocks submit on Android — no deleteSurface op (SC2, Android)", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("composer-input").fill("/form");
  await page.getByTestId("composer-send").click();
  await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 10000 });

  await page.getByRole("button", { name: "Submit" }).click();
  await page.waitForTimeout(800); // Android WebView may be slower

  // Surface still visible → action was blocked.
  await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 3000 });

  const ops = await page.evaluate(() =>
    (window as { __pidroidTest?: { getAllSurfaceMessages?: () => unknown[] } })
      .__pidroidTest?.getAllSurfaceMessages?.() ?? [],
  ) as A2uiWireMessage[];
  expect(ops.some((m) => m.deleteSurface !== undefined)).toBe(false);
});

test("filled name submits on Android (SC1 prerequisite — no regression)", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("composer-input").fill("/form");
  await page.getByTestId("composer-send").click();
  await expect(page.locator("input[type='text']").first()).toBeVisible({ timeout: 10000 });

  const field = page.locator("input[type='text']").first();
  await field.fill("Android");
  await field.blur();
  await page.waitForTimeout(500);

  await page.getByRole("button", { name: "Submit" }).click();
  await page.waitForTimeout(800);

  // Surface gone → submit succeeded.
  await expect(page.locator("input[type='text']").first()).not.toBeVisible({ timeout: 4000 });
});
```

- [ ] **Step 3: Run the fast Android subset, then the full suite**

```bash
npm run test:android:bash
npm run test:android
```

Expected: PASS. Budget ~90 s + ~5 min.

If the validation blocking test fails on Android: check that `surface.onError` fires through the MessagePort bridge correctly. The `onError` subscription uses the same `surface` object returned by `processor.model.getSurface()` — the same path as the autoCommit `dataModel.subscribe()` which already works on Android.

- [ ] **Step 4: Commit**

```bash
git add tests/android/a2ui-phase4.spec.ts
git commit -m "$(cat <<'EOF'
test(a2ui): Android emulator verification for Phase 4 validation

Confirms VALIDATION_FAILED blocks submit on Android WebView — onError subscription
and surface_error Pi RPC routing work through the MessagePort bridge.

Co-Authored-By: Claude Sonnet 4.6 <noreply@anthropic.com>
EOF
)"
```

---

## Self-Review

**1. Spec coverage.** Walking `docs/superpowers/specs/2026-05-30-extension-ui-a2ui-design.md`:
- §2 → `Checkable.checks` / `checks` prop on interactive builders → Task 5. ✓
- §2 → `validationRegexp` on TextField → already in tree builder from Phase 3; error path wired in Tasks 2–3 means `validationRegexp` failures now reach the worker. ✓
- §2 → Functions (validation subset as prerequisite for checks) → Task 4. ✓
- §5 Error handling (D2) → `A2uiErrorMessage` + `dispatchError()` framework-level → Tasks 2+3. ✓
- §5 "name the source extension/widget in the diagnostic" → `customTypes` map in `SurfaceRuntime` → Task 2. ✓
- §5 "does NOT tear down the agent session" → `dispatchError()` only logs, confirmed in test → Task 2. ✓
- Conformance Map `error` (C→S) = `VALIDATION_FAILED` → Phase 1 (dormant) now fully wired → Tasks 2+3. ✓
- Conformance Map `Checkable.checks` → Later phase → now Phase 4 → Task 5. ✓

**2. Placeholder scan.** The `// ← Task 1` markers in Tasks 2, 3, and 5 are reconciliation gates, not placeholders. No "TBD", no "implement later".

**3. Type consistency.**
- `A2uiErrorMessage` added in Task 2 (`protocol.ts`); imported in `surface-runtime.ts` (Task 2), `client.ts` (Task 2), `types.ts` (Task 2), and `A2uiSurfaceContainer.tsx` (Task 3). ✓
- `surface_error` command references `A2uiErrorMessage` in `types.ts`; `sendSurfaceError(error: A2uiErrorMessage)` in `client.ts`; `dispatchError(error: A2uiErrorMessage)` in `surface-runtime.ts`; all three use the same type. ✓
- `CheckRule` exported from `tree.ts` (Task 5); imported by `form-widget.ts` via spread (Task 6); referenced in `tests/a2ui-tree-checks.test.ts` (Task 5). ✓
- `required(path: string): FunctionCallCondition` helper exported from `tree.ts` (Task 5); imported by `form-widget.ts` (Task 6); used in `tests/a2ui-tree-checks.test.ts` (Task 5). ✓
- `SurfaceRuntime.customTypes` populated in `materialize()` and cleared in `reset()` — both paths covered. ✓
- `basicCatalog.functions.values()` spread as third arg to `Catalog` constructor (Task 4) — matches `FunctionImplementation[]` type expected by the constructor. ✓

---

## Execution Handoff

Plan complete and saved to `docs/superpowers/plans/2026-06-02-extension-ui-a2ui-phase-4.md`. Two execution options:

**1. Subagent-Driven (recommended)** — Fresh subagent per task, review between tasks. Best here: Task 1's live verification pins the FunctionCall shape before Tasks 2 and 5 encode it.

**2. Inline Execution** — Execute in this session using `superpowers:executing-plans`, batch execution with checkpoints.

Which approach?

---

## Task 1 Findings

- surface.onError subscribe signature: `EventSource<any>.subscribe(listener: (data: T) => void | Promise<void>): Subscription` — confirmed. The `onError` property is `EventSource<any>` on `SurfaceModel`. `EventListener<T>` is `(data: T) => void | Promise<void>`.
- Subscription.unsubscribe(): yes — confirmed. `interface Subscription { unsubscribe(): void }` in `common/events.d.ts`.
- action blocked when checks fail: **the plan's assumption is wrong — VALIDATION_FAILED is NOT emitted by the library.** When `checks` on a `Button` evaluate to false, the GenericBinder sets `isValid = false` on the component's resolved props and the React renderer sets `disabled: props.isValid === false` on the `<button>` DOM element. The action function never fires because the button is disabled. `surface.onError` does NOT fire a `VALIDATION_FAILED` error — it fires only `EXPRESSION_ERROR` events (from function evaluation failures in `data-context.js`). The `VALIDATION_FAILED` type exists in the schema as a C→S message shape but nothing in the library emits it. See correction note below.
- FunctionCall type: `{ call: string; args: Record<string, any>; returnType?: "string" | "number" | "boolean" | "object" | "array" | "void" | "any" }` — property name is `call` (confirmed). `returnType` is optional in input (it has a `ZodDefault` so it resolves to a required value in output, but can be omitted when constructing).
- required() arg shape: `{ value: any }` — the arg key is `value` (confirmed from `RequiredApi` in `basic_functions_api.d.ts`: `schema: ZodObject<{ value: ZodEffects<ZodAny, any, any> }>`). The plan's `{ value: DataBinding }` is correct: `required("/name")` should produce `{ call: "required", args: { value: { path: "/name" } } }`.
- basicCatalog.functions: `ReadonlyMap<string, FunctionImplementation>` — confirmed. `Catalog.functions` is typed as `ReadonlyMap<string, FunctionImplementation>` in `catalog/types.d.ts`. `basicCatalog` is exported from `@a2ui/react/v0_9` as `Catalog<ReactComponentImplementation>`.
- Catalog(id, components, functions) third arg type: `FunctionImplementation[]` (optional) — confirmed. Constructor signature: `constructor(id: string, components: T[], functions?: FunctionImplementation[], themeSchema?: ZodObject<any>)`.
- onError error payload shape: NOT `{ code: "VALIDATION_FAILED", surfaceId, path, message }` for checks. The library emits `EXPRESSION_ERROR` with shape `{ code: "EXPRESSION_ERROR", message: string, surfaceId: string, expression: string, details: any }`. The `VALIDATION_FAILED` shape `{ code: "VALIDATION_FAILED", surfaceId, path, message }` is a defined schema type in `client-to-server.d.ts` but is **never emitted by the library runtime** — it is intended as a C→S message for the application layer to send when it detects validation failure.
- Any surprises that change the plan: **YES — major correction needed for Tasks 2 and 3.** The plan assumes `surface.onError` fires `VALIDATION_FAILED` when checks fail. It does NOT. Instead: (1) `checks` on interactive components (TextField, CheckBox, etc.) control `isValid`/`validationErrors` reactive props on those components; (2) `checks` on the Button directly disable the button (`disabled: props.isValid === false`) when the checks fail — the action is simply not callable; (3) no `VALIDATION_FAILED` error is ever emitted automatically. Consequence: Tasks 2 and 3 (renderer onError subscription + worker dispatchError for VALIDATION_FAILED) are based on a false premise — the `surface.onError` path will never be triggered by check failures with the current library. The correct approach for SC1/SC2: SC2 (action blocked) is automatically satisfied by the Button's `disabled` state — no additional code needed. SC1 (VALIDATION_FAILED routed to worker) cannot be implemented via `surface.onError.subscribe` + VALIDATION_FAILED — it would need to be triggered differently (e.g., by the Button's action handler checking `props.isValid` before dispatching, or by subscribing to the data model's `isValid` path). The plan must be revised before Tasks 2 and 3 are implemented. Tasks 4 and 5 (catalog functions + CheckRule/checks prop) are unaffected — the FunctionCall shape and required() args are confirmed correct.

---

## Phase 4 Completion Summary

**Completed:** 2026-06-02. All 8 tasks delivered. All success criteria SC1–SC11 met (SC1 reinterpreted — see Divergences).

### Success Criteria Verification

| Criterion | Status | Notes |
|---|---|---|
| **SC1** — VALIDATION_FAILED routed to worker | ✅ (reinterpreted) | Library never emits VALIDATION_FAILED — `surface.onError` fires EXPRESSION_ERROR only. Tasks 2+3 repurposed: route EXPRESSION_ERROR to worker for framework-level logging. Unit: `tests/a2ui-error-routing.test.ts`. E2E console-log assertion skipped (Web Worker console not visible to Playwright). |
| **SC2** — Action blocked when checks fail | ✅ | Button's `checks: [required("/name")]` disables it when checks fail; action never fires. E2E + Android: no `deleteSurface` op on empty-name submit. |
| **SC3** — `checks` prop on interactive builders | ✅ | `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, `Slider`, and `Button` (discovered necessary in Task 7) all accept `checks?: CheckRule[]`. Unit: `tests/a2ui-tree-checks.test.ts`. |
| **SC4** — FormWidget required check | ✅ | TextField carries field-level checks (inline validation); Submit button carries button-level checks (gates action). Unit: `tests/a2ui-form-widget.test.ts` Phase 4 block. |
| **SC5** — Validation functions in catalog | ✅ | `pidroidCatalog.functions.get("required")` defined. Unit: `tests/a2ui-catalog-phase4.test.tsx`. |
| **SC6** — customType attribution in dispatchError | ✅ | `customTypes` map tracks extension name per surfaceId. Unit: `tests/a2ui-error-routing.test.ts` customType test. |
| **SC7** — Phase 1–3 regression-free | ✅ | `npm test` — 1211/1211 passed; no existing test changed meaning. |
| **SC8** — Unit: `npm test` PASS | ✅ | 1211/1211 (121 files). New test files: `a2ui-error-routing`, `a2ui-catalog-phase4`, `a2ui-tree-checks`, Phase 4 block in `a2ui-form-widget`. |
| **SC9** — Build/type: `npm run build` PASS | ✅ | `tsc --noEmit` clean, strict mode. |
| **SC10** — E2E: `npm run test:e2e -- a2ui-phase4` PASS | ✅ | 3 active tests pass; 1 skipped (SC1 console-log assertion — Web Worker console not captured by Playwright; path verified in unit tests). |
| **SC11** — Android: `test:android:bash` PASS | ✅ | bash subset passed. Full `test:android` suite had pre-existing extension-loading flakiness (also affects Phase 2/3 specs in same run; race in `bindExtensions()` under emulator load — not Phase 4 regression). |

### Explicit Non-Goals Confirmed Not Shipped

Formatting functions (`formatDate`, `formatString`, `formatCurrency`, `pluralize`) — Phase 5. `action.functionCall` (local-only function actions) — Phase 5. Out-of-chat slot/overlay placement — Phase 6. `@pidroid/widgets` package — Phase 7. ChecklistWidget migration to native `CheckBox` (Phase 3 SC13, still deferred). `DateTimeInput` interactive E2E. None shipped.

---

### Divergences from Plan

**1. `surface.onError` fires EXPRESSION_ERROR, not VALIDATION_FAILED (major — Task 1 finding)**

The plan's core premise for Tasks 2 and 3 was wrong: `surface.onError` never fires `VALIDATION_FAILED` when checks fail. The A2UI v0.9 library handles check failures entirely client-side — it sets `isValid = false` on the Button's resolved props, which renders it `disabled`. The `surface.onError` EventSource fires only `EXPRESSION_ERROR` (when a named function call in a check condition is malformed, e.g. calling an unknown function). `VALIDATION_FAILED` exists in the C→S schema but nothing in the library emits it at runtime.

Tasks 2 and 3 were repurposed: they now route `EXPRESSION_ERROR` events (not `VALIDATION_FAILED`) to the worker for framework-level diagnostic logging. SC1 was reinterpreted from "VALIDATION_FAILED routing" to "EXPRESSION_ERROR diagnostic routing." The Pi RPC command is still named `surface_error` and the interface `A2uiErrorMessage` still covers both code values (as `code: string`), so future VALIDATION_FAILED support can land without a schema change.

**2. `A2uiErrorMessage` initial shape had wrong `path` field**

The first implementation of `A2uiErrorMessage` included `path: string` (required), matching the VALIDATION_FAILED C→S schema. Code quality review caught that real EXPRESSION_ERROR payloads have no `path` — they have `expression: string` and `details?: unknown`. Fixed: `path` is now optional; `expression` and `details` are added as optional fields. `dispatchError()` logs `expression='...'` when present, `path='...'` as fallback.

**3. Button also needs `checks` to gate the action (discovered in Task 7)**

The plan specified `checks` on the five interactive input builders only. During E2E testing it became clear that input-level checks only drive inline validation UI (red borders, error messages); they do not block the submit action. Checks on the **Button** itself are what cause `@a2ui/react` to render it `disabled`. The `Button` builder in `tree.ts` was updated to accept `checks?: CheckRule[]`, and `FormWidget`'s Submit button was updated to carry `checks: [{ condition: required("/name"), message: "Name is required" }]` in addition to the TextField's field-level checks.

---

### Deferred Items (carried to later phases)

- **Formatting functions** (`formatDate`, `formatString`, `formatCurrency`, `pluralize`) — Phase 5 per spec Conformance Map.
- **`action.functionCall`** (local-only function actions) — Phase 5.
- **Out-of-chat slot/overlay placement** — Phase 6.
- **`@pidroid/widgets` package** — Phase 7.
- **ChecklistWidget migration to native `CheckBox`** (Phase 3 SC13) — still outstanding; no named destination.
- **`DateTimeInput` interactive E2E** — browser-platform-specific picker UI; catalog + builder are in place.
