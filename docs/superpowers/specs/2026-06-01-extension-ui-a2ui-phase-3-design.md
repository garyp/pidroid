# A2UI Phase 3 — Native Interactive Inputs + Two-Way Binding: Design

**Status:** Approved. Ready for implementation planning.

**Date:** 2026-06-01

**Phase goal** (from the main spec): Adopt `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, and `Slider` with silent local data-model mutation and the `autoCommit` renderer flag. *Goal: form-style input where the renderer reflects edits locally and notifies the worker, without a `Button` per change.*

**Spec reference:** `docs/superpowers/specs/2026-05-30-extension-ui-a2ui-design.md` §2 (Catalog), §3 (Worker-side API, data model), §5 (Renderer, action routing), Phase Roadmap (Phase 3 row), Conformance Map rows: "Input two-way binding", `autoCommit`.

This document captures Phase 3-specific design decisions that are not fully pinned in the main spec.

---

## What Phase 3 adds

| Area | Deliverable |
|---|---|
| Catalog | `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, `Slider` — all from `@a2ui/react` `basicCatalog`. `PIDROID_CATALOG_TYPES` grows 9 → 14. |
| `autoCommit` mechanism | Surface-level flag. Renderer fires `"$autoCommit"` actions on bound input changes. Widget handles in `onAction()`. |
| Tree builders | Five new functions in `tree.ts`. All extended into `pi.ui` via `extension-host.ts`. |
| Sample widget | `SampleFormWidget` — multi-input form demonstrating autoCommit + submit via Button. |
| Checklist migration | *(Separate, cuttable task)* Update `ChecklistWidget` from Button-rows to native `CheckBox` + autoCommit. |

**Explicit non-goals (Phase 3):**
- `Checkable.checks` / `VALIDATION_FAILED` → Phase 4.
- Catalog functions (`formatString`, `openUrl`, …) → Phase 5.
- Out-of-chat slots / overlays → Phase 6.
- Theming wire schema, resize, `@pidroid/widgets` → Phase 7.

---

## Section 1 — The `autoCommit` Mechanism

### Overview

A2UI's input components (`CheckBox`, `TextField`, `Slider`, etc.) write to the client data model **locally and silently** — the worker is not notified. `autoCommit` bridges this gap: when enabled for a surface, the renderer fires a typed action to the worker every time a bound input value changes.

The worker handles the action in `widget.onAction()` and calls `surface.setData(path, value)` to keep its authoritative copy in sync.

### Worker-side API

```typescript
// Surface.create() gains an optional options parameter:
create(
  rootBuilder: TreeNode,
  initialData: Record<string, unknown>,
  options?: { autoCommit?: boolean }
): void
```

When `options.autoCommit === true`, the `createSurface` A2UI message carries `autoCommit: true` alongside `surfaceId` and `catalogId`. The de-risking task (Task 1) confirms the A2UI v0.9 schema allows this extra field; if `unevaluatedProperties: false` blocks it, the fallback is an optional `pidroidOptions?: { autoCommit?: boolean }` field on the `surface_op` Pi RPC envelope (extending `src/pi-rpc/types.ts`).

### Renderer-side implementation

**Primary path — `MessageProcessor` subscription (Approach C):**
If `@a2ui/web_core`'s `MessageProcessor` exposes a `onLocalModelChange` (or equivalent) callback, subscribe per-surface when `autoCommit: true`. On any local model write, fire the `$autoCommit` action. This is the cleanest implementation: zero changes to basicCatalog component code. Task 1 confirms availability.

**Fallback — basicCatalog input HOC wrapping (Approach A):**
If no subscription hook exists, wrap each input component implementation (for `autoCommit` surfaces only) with a thin React HOC that intercepts the component's `onChange`/`onValueChange` prop and fires the action. The wrapper passes all other props through unmodified.

The renderer determines which path to use **once** at surface creation time (based on whether the `MessageProcessor` hook is available). Both paths produce the same action shape.

### Action protocol

The renderer fires a standard `A2uiActionMessage`:

```typescript
{
  name: "$autoCommit",        // reserved prefix; never collides with application events
  surfaceId: "...",
  sourceComponentId: "...",   // the component whose value changed
  timestamp: "...",           // ISO-8601
  context: {
    path: "/some/json/pointer",  // the data model path that changed
    value: <new value>,          // the resolved new value (string | number | boolean | …)
  }
}
```

The `$` prefix is a PiDroid convention for infrastructure actions. Widgets check `action.name === "$autoCommit"` to handle these separately from application events.

### Worker-side handling pattern

```typescript
onAction(action: A2uiActionMessage): void {
  if (action.name === "$autoCommit") {
    const { path, value } = action.context as { path: string; value: unknown };
    this.surface.setData(path, value);
    return;
  }
  // ... application event handling
}
```

`SurfaceRuntime` routes `$autoCommit` actions normally through `widget.onAction()` — no special interception. This keeps the dispatch path uniform and makes the widget's data flow explicit.

---

## Section 2 — Catalog Additions

All five types are in `@a2ui/react`'s `basicCatalog`. They are pulled via the established `basicCatalog.components.get(type)` pattern — **no custom React components needed** (unlike Phase 2's `ProgressBar`). For the Approach A fallback, thin wrapper components are added in `src/ui/a2ui/components/` only if the `MessageProcessor` hook is absent.

Exact prop shapes are confirmed in Task 1 against the installed `@a2ui/react` type definitions. Design-time expectations:

| Type | Key props | Bound value type |
|---|---|---|
| `CheckBox` | `label: string`, `value: boolean` | `boolean` |
| `TextField` | `label?: string`, `value: string`, `variant?: "shortText" \| "longText" \| "number" \| "obscured"`, `placeholder?: string`, `validationRegexp?: string` | `string` |
| `ChoicePicker` | `options: { label: string, value: string }[]`, `value: string \| string[]`, `variant: "mutuallyExclusive" \| "multipleSelection"` | `string` (single) or `string[]` (multi) |
| `DateTimeInput` | `value: string` (ISO-8601), `enableDate?: boolean`, `enableTime?: boolean`, `label?: string` | `string` |
| `Slider` | `value: number`, `min?: number`, `max?: number`, `step?: number`, `label?: string` | `number` |

> **Slider vs ProgressBar**: `Slider` is an interactive input (Phase 3); `ProgressBar` is a display-only indicator (Phase 2). They coexist in `urn:pidroid:catalog:v1`. A `Slider` with `value: bind("/progress")` + `autoCommit` is a valid progress input; a `ProgressBar` with the same binding is a read-only display.

`PIDROID_CATALOG_TYPES` after Phase 3: `Text`, `Row`, `Column`, `Button`, `Card`, `Image`, `Icon`, `Divider`, `ProgressBar` (Phase 1+2) + `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, `Slider` (Phase 3) = **14 types**.

---

## Section 3 — Tree Builders

Five new leaf-node builder functions appended to `src/agent/widgets/tree.ts`. All values accept `number | DataBinding`, `string | DataBinding`, or `boolean | DataBinding` as appropriate. Added to `wrapped["ui"]` in `extension-host.ts` (tree builders only, not widget classes).

Design-time signatures (Task 1 reconciles against actual prop shapes):

```typescript
function CheckBox(opts: { label: string; value: boolean | DataBinding; props?: Record<string, unknown> }): TreeNode

function TextField(opts: {
  value: string | DataBinding;
  label?: string;
  variant?: "shortText" | "longText" | "number" | "obscured";
  placeholder?: string;
  validationRegexp?: string;
  props?: Record<string, unknown>;
}): TreeNode

function ChoicePicker(opts: {
  options: Array<{ label: string; value: string }>;
  value: string | string[] | DataBinding;
  variant: "mutuallyExclusive" | "multipleSelection";
  label?: string;
  props?: Record<string, unknown>;
}): TreeNode

function DateTimeInput(opts: {
  value: string | DataBinding;
  enableDate?: boolean;
  enableTime?: boolean;
  label?: string;
  props?: Record<string, unknown>;
}): TreeNode

function Slider(opts: {
  value: number | DataBinding;
  min?: number;
  max?: number;
  step?: number;
  label?: string;
  props?: Record<string, unknown>;
}): TreeNode
```

---

## Section 4 — Sample Form Widget

### Purpose

Proves autoCommit works across multiple input types in one surface. No new custom message type is needed — the surface is driven entirely by A2UI operations; the chat entry is just an anchor.

### Surface structure

```
Card(
  Column([
    Text("Sample Form", { variant: "h3" }),
    TextField({ label: "Name", value: bind("/name") }),
    CheckBox({ label: "Active", value: bind("/active") }),
    ChoicePicker({
      label: "Priority",
      options: [{ label: "Low", value: "low" }, { label: "High", value: "high" }],
      value: bind("/priority"),
      variant: "mutuallyExclusive",
    }),
    Slider({ label: "Weight (0–100)", value: bind("/weight"), min: 0, max: 100 }),
    Row({ children: [
      Button({ child: Text("Submit"), action: { event: { name: "submit" } } }),
    ]}),
  ])
)
```

Initial data model: `{ name: "", active: false, priority: "low", weight: 50 }`.

### Widget behaviour

- `autoCommit: true` — every input change fires `$autoCommit`; `onAction("$autoCommit")` calls `surface.setData(path, value)` to keep the authoritative copy current.
- `onAction("submit")` — reads `surface.snapshot()` for the current model, emits a `display: false` `pi.sendMessage()` recording the submitted values, then calls `surface.delete()`.

### Files

- `src/agent/widgets/form-widget.ts` — `FormWidget` class
- `src/extensions-default/sample-form.ts` — factory: registers `"form"` renderer + `/form` command
- Worker: loads `sampleFormFactory` alongside `sampleChecklistFactory` / `sampleProgressFactory`
- Renderer: registers `"form"` in `builtins.tsx`

---

## Section 5 — Checklist Migration (Separate, Cuttable Task)

### What changes

`ChecklistWidget` currently builds rows as `Button(child: Text)` per item. Phase 3 replaces these with native `CheckBox` components bound to the per-item `done` boolean, with `autoCommit: true` on the surface.

New row structure:
```
Row([
  CheckBox({ label: bind("label"), value: bind("done") })
])
```

The root is still `Column` with a `ChildList` template over `/items`. The `Button` wrapper is removed; the `CheckBox` owns both the label display and the toggle interaction.

### Behaviour changes

| Before (Phase 1) | After (Phase 3) |
|---|---|
| Tap row Button → worker action `"toggle"` → `surface.setData(...)` | Tap CheckBox → local model mutates immediately → renderer fires `$autoCommit` → worker `surface.setData(...)` |
| Visual feedback after round-trip | Instant local flip; worker confirms asynchronously |
| `action.event.name === "toggle"` with `{ index }` context | `action.name === "$autoCommit"` with `{ path: "/items/<n>/done", value: true|false }` |

### Worker-side

`ChecklistWidget.onAction()` handles `$autoCommit` by parsing the path to extract the item index, updating the authoritative item list, and emitting a `display: false` persistence snapshot. The `"toggle"` event handler is removed.

### Test impact

Phase 1 unit tests that assert Button-row structure in `updateComponents` need updating. Phase 1 E2E tests that click a Button row need updating to check the `CheckBox` directly. The user-visible behaviour (item toggles, persists across reload) is identical.

---

## Recorded Decisions

| Decision | Choice | Rationale |
|---|---|---|
| `autoCommit` control | Surface-level (`Surface.create()` option) | Analogous to A2UI's `sendDataModel`; worker explicitly opts in per-surface. |
| `autoCommit` wire location | `createSurface` message field (Task 1 confirms schema; fallback: `surface_op` Pi RPC envelope) | Keeps surface config co-located with its creation event. |
| `autoCommit` action dispatch | Widget handles `$autoCommit` in `onAction()` | Explicit; widget code is self-documenting about its data flow. |
| `autoCommit` action name | `"$autoCommit"` | `$` prefix reserves infrastructure namespace, avoiding collisions with application event names. |
| autoCommit renderer implementation | Approach C (`MessageProcessor` hook) if available; Approach A (HOC wrapping) as fallback | Approach C has zero changes to basicCatalog component code; Approach A is the proven fallback. Task 1 determines which applies. |
| Checklist migration | Separate cuttable task within Phase 3 | Keeps the core input + autoCommit work independent; migration is significant but optional for Phase 3 success. |
| Sample widget | `SampleFormWidget` with Name/Active/Priority/Weight inputs + Submit button | Exercises autoCommit across 4 input types in one surface; submit via Button proves they coexist. |
