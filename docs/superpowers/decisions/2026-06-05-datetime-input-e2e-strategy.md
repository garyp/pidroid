# DateTimeInput E2E Test Strategy

**Date:** 2026-06-05
**Status:** Decision

## Context

DateTimeInput E2E tests have been deferred since Phase 3 because the native
browser date picker (rendered by `@a2ui/react`'s `DateTimeInput`) is not
straightforwardly automatable via Playwright's click-and-type interface.
The component renders an HTML `<input type="date">` (or `type="datetime-local"`
or `type="time"`) whose picker UI is OS/browser-controlled and not DOM-addressable.

The component (`node_modules/@a2ui/react/chunk-MSVIM4WN.js`, line 1291) wires a
standard React `onChange` handler (`handleChange`) that reads `e.target.value`
and calls `setValue(valuePath, newValue)`. This `setValue` call updates the A2UI
data model, which triggers the `$autoCommit` subscription in
`src/ui/renderers/A2uiSurfaceContainer.tsx` to fire the worker-side round-trip.
The concern about "picker interaction" is therefore a non-issue for value-setting
tests: we never need to open the picker.

## Options Evaluated

### Option A — Direct `input.value` setting via `page.fill()` + `dispatchEvent("change")`

`page.fill('input[type="date"]', '2026-06-05')` writes to the underlying
`<input>` directly, bypassing the picker dialog entirely. Playwright 1.60's
`fill()` sets the DOM `.value` property directly for date inputs (similar to
how it works for text inputs). The call does not trigger a synthetic React
`change` event, so `dispatchEvent("change")` is required afterward to fire
`handleChange` and propagate the value into the A2UI data model.

This is structurally identical to how `Slider` is tested in SC5:
```
await slider.fill("75");
await slider.dispatchEvent("input");  // triggers React onChange
await page.keyboard.press("Tab");     // triggers onBlur if present
```

`DateTimeInput` has no `onBlur` path — `handleChange` fires on every `onChange`
— so `fill` + `dispatchEvent("change")` is sufficient.

**Result:** Viable. This approach does not require the OS date picker and produces
a deterministic `updateDataModel` event via the full autoCommit chain.

### Option B — Scope tests to rendering and data-model binding only

Verify that:
- The component renders with the initial bound value from `surface.create()`.
- A programmatic `updateDataModel` call changes the displayed value.
- Skip any form of value-setting from the test.

**Result:** Sufficient as a fallback but unnecessary given Option A's viability.
Option B would leave the `$autoCommit` path for `DateTimeInput` untested at the
E2E layer, which is the most important integration to verify (it is the same path
exercised by CheckBox, TextField, ChoicePicker, and Slider in SC2–SC5).

### Option C — `page.evaluate()` to set `valueAsDate` via prototype setter

Use `page.evaluate()` to call `Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, '2026-06-05')` followed by a synthetic `Event` dispatch.

**Result:** Viable but unnecessary complexity. React 19 listens to the real DOM
`change` event — `dispatchEvent(new Event("change", { bubbles: true }))` is what
`page.dispatchEvent("change")` sends, and that is sufficient. Option C is the
right tool when a framework intercepts the property setter (e.g., Vue or React 16
with synthetic event pooling), but React 19 does not require the prototype-setter
trick for `onChange`.

## Decision

**Option A** — `page.fill()` + `dispatchEvent("change")`.

This is the minimal extension of the existing Slider pattern (SC5) to date inputs.
It exercises the full `onChange → setValue → dataModel → $autoCommit →
updateDataModel` chain without any OS picker interaction, and it requires zero new
infrastructure.

## Implementation

### Changes made

**`src/agent/widgets/form-widget.ts`**
- Added `DateTimeInput` to the `FormWidget` component tree, bound to `/date`
  with `enableDate: true, enableTime: false` (renders `<input type="date">`).
- Added `"/date": ""` to the initial data model passed to `surface.create()`.
- Added `DateTimeInput` to the import from `./tree`.

**`tests/e2e/a2ui-phase3.spec.ts`**
- Added **SC6** — `DateTimeInput autoCommit`:
  - Locates `input[type="date"]`.
  - Calls `fill("2026-06-05")` + `dispatchEvent("change")`.
  - Waits for `getAllSurfaceMessages()` to contain `updateDataModel { path: "/date", value: "2026-06-05" }`.
  - Asserts the op is present.

**`docs/superpowers/decisions/2026-06-05-datetime-input-e2e-strategy.md`**
- This document.

## Why the deferral history is now resolved

The prior deferrals assumed that testing `DateTimeInput` required automating the
OS date picker. Inspection of the `@a2ui/react` bundle shows the component stores
value in controlled React state via `useState` + `onChange`, not via a shadow
DOM date picker. Playwright's `fill()` on `input[type="date"]` sets `.value`
directly, and the standard DOM `change` event dispatch is sufficient to trigger
React's synthetic event handler. No picker interaction is required or involved.
