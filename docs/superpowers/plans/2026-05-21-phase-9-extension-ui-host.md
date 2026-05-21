# Phase 9: ExtensionUIHost — Full Method Set

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement the 13 remaining `ExtensionUIHost` methods so extensions can use the full `ctx.ui.*` surface without receiving silent error responses.

**Architecture:** Each `extension_ui_request` event is dispatched through `ExtensionUIHost.tsx`'s `switch (head.method)` table. The independent methods (`confirm`, `select`, `input`, `notify`, `open_url`) are pure UI overlays with no dependency on Phase 8 surfaces. The dependent methods (`editor`, `setTitle`, `setWidget`, `setStatus`, `setFooter`, `setEditorText`, `setEditorComponent`, `setWorkingMessage`) read or write into Phase 8 ChatView components (`Header`, `WidgetSlot`, `Footer`, `Editor`, `WorkingIndicator`); those cases stash state lifted into `ChatView` props rather than blocking the whole phase. New param types are added to `src/pi-rpc/types.ts`; new handler functions mirror the `handlePlatformApproval`/`handleGateToolCall` pattern in `src/ui/extension-ui-handlers.ts`; new React sheets/toasts/dialogs go in dedicated files under `src/ui/`.

**Tech Stack:** React 19, TypeScript strict mode, Vite, Vitest (unit), Playwright (E2E), `@tauri-apps/api/core` (`invoke` for `open_url`), existing Pi RPC client/server plumbing.

**Dependencies:**
- Tasks 2–4 (`confirm`, `select`, `input`, `notify`, `open_url`) are independent — no Phase 8 dependency.
- Task 5 (`editor` overlay) is also independent — it creates a standalone full-screen overlay, not the Phase 8 `Editor`.
- Task 6 (`setTitle`, `setWorkingMessage`, `setStatus`, `setFooter`) depends on **Phase 8a** (`Header`, `WorkingIndicator`, `Footer` prop interfaces).
- Task 7 (`setWidget`, `setEditorText`, `setEditorComponent`) depends on **Phase 8a** (`WidgetSlot` prop interface) and **Phase 8c** (`EditorProps.editorText` / `EditorApi` from `onEditorReady`).
- Tasks 6–7 may implement stubs that log a warning and resolve `{ ok: true, value: null }` until Phase 8 components land. Replace stubs with real wiring once Phase 8a/8c are complete.

---

## File Map

**New files (Tasks 1–9):**
- `docs/ux/phase-9-extension-ui-design.md` — UX design artifact (Task 1)
- `src/ui/ConfirmDialog.tsx` — alert dialog for `confirm` (Task 2)
- `src/ui/SelectSheet.tsx` — bottom sheet for `select` (Task 3)
- `src/ui/InputSheet.tsx` — text prompt sheet for `input` (Task 4)
- `src/ui/Toast.tsx` — snackbar/toast for `notify` (Task 4)
- `tests/extension-ui-confirm.test.ts` — unit tests for confirm handler (Task 2)
- `tests/extension-ui-select.test.ts` — unit tests for select handler (Task 3)
- `tests/extension-ui-input-notify.test.ts` — unit tests for input + notify handlers (Task 4)
- `tests/e2e/extension-ui-confirm.spec.ts` — Playwright journey for confirm (Task 2)
- `tests/e2e/extension-ui-select.spec.ts` — Playwright journey for select (Task 3)
- `tests/e2e/extension-ui-input-notify.spec.ts` — Playwright journeys for input + notify (Task 4)
- `tests/e2e/extension-ui-host-journey.spec.ts` — multi-step journey tests (Task 9)

**Modified files:**
- `src/pi-rpc/types.ts` — add `ExtensionUIMethod` union members + param interfaces (Tasks 1+, 2, 3, 4, 5, 6, 7)
- `src/ui/extension-ui-handlers.ts` — add handler functions for each method (Tasks 2, 3, 4, 5, 6, 7)
- `src/ui/ExtensionUIHost.tsx` — add `switch` cases, wire up new components (Tasks 2, 3, 4, 5, 6, 7)
- `src/ui/ChatView.tsx` — lift state for dependent-method slots (Tasks 5, 6, 7); pass props to ExtensionUIHost
- `tests/e2e/fixtures/tauri-mock.ts` — add `open_url` mock (Task 4)

---

## Task 1: UX Design Document

**Files:**
- Create: `docs/ux/phase-9-extension-ui-design.md`

- [ ] **Step 1: Create the UX design directory and write the artifact**

Create `docs/ux/phase-9-extension-ui-design.md` with the following content. This document governs all visual decisions for Tasks 2–7; read it before touching any component.

```markdown
# Phase 9 Extension UI — UX Design

**Date:** 2026-05-21
**Status:** Approved for implementation

## Terminal-aesthetic constraints

All dialogs, sheets, and toasts must honour:
- Dark theme by default; colours from `var(--bg)`, `var(--fg)`, `var(--border)`, `var(--accent)`
- Monospace font throughout
- Compact, dense layouts — no large padding, no rounded corners > 4px
- Touch targets ≥ 44×44 px for Android

---

## `confirm` — Alert dialog (modal)

**Surface:** Centred modal overlay with backdrop (not full-screen).

**Layout:**
```
┌─────────────────────────────┐
│ [title]                     │
│                             │
│ [message]                   │
│                             │
│  [Cancel]   [OK]            │
└─────────────────────────────┘
```
- Title: bold, 1.0em. Optional — omit row if absent.
- Message: monospace, 0.9em, up to 5 lines before scroll.
- Buttons: right-aligned, 44px touch targets. Default-confirm gets `var(--accent)` background.
- Timeout: if `timeoutMs` provided, show a progress bar beneath the message draining left-to-right. On expire, auto-dismiss as `false` (cancelled).
- Keyboard: Enter → confirm, Escape → cancel.
- `aria-modal="true"`, `role="alertdialog"`.

**Return value:** `{ ok: true, value: { confirmed: boolean } }`

---

## `select` — Bottom sheet with option list

**Surface:** Slides up from the bottom (translate Y animation, 150ms ease-out). Backdrop dims content above. Dismissible by tapping backdrop → returns `{ ok: false, error: "dismissed" }`.

**Layout:**
```
┌─────────────────────────────┐
│ [title]                     │  ← optional drag handle at top
│─────────────────────────────│
│ ○ Option A                  │  ← radio-style highlight on tap
│ ○ Option B                  │
│ ○ Option C                  │
│─────────────────────────────│
│             [Cancel]        │
└─────────────────────────────┘
```
- Options are plain strings; no icons.
- Tapping an option immediately resolves — no explicit OK button.
- Max visible height: 60vh; scrolls for longer lists.
- Timeout: same progress-bar pattern as `confirm`, auto-selects nothing (resolves `ok: false, error: "timeout"`).
- `role="dialog"`, option list uses `role="listbox"` + `role="option"`.

**Return value:** `{ ok: true, value: { index: number, label: string } }` or `{ ok: false, error: "dismissed" | "timeout" }`

---

## `input` — Text prompt sheet

**Surface:** Bottom sheet, same slide-up animation as `select`. Backdrop tap → cancel.

**Layout:**
```
┌─────────────────────────────┐
│ [title]                     │
│─────────────────────────────│
│ [placeholder text input]    │  ← single-line; multiline if `multiline: true`
│─────────────────────────────│
│  [Cancel]         [Submit]  │
└─────────────────────────────┘
```
- Auto-focuses input on mount (mobile keyboard opens immediately).
- `defaultValue` pre-fills the input.
- Submit disabled when input is empty and `required: true`.
- Timeout: same progress-bar pattern; auto-resolves with `ok: false, error: "timeout"`.
- `role="dialog"`.

**Return value:** `{ ok: true, value: { text: string } }` or `{ ok: false, error: "cancelled" | "timeout" }`

---

## `editor` — Full-screen monospace editor

**Surface:** Full-screen overlay (100vw × 100vh, z-index above all other UI). Replaces `$VISUAL`/`$EDITOR` semantics from the design spec §7.2.

**Layout:**
```
┌─────────────────────────────┐
│ [filename / title]   [Save] │  ← top bar with 44px touch targets
│─────────────────────────────│
│                             │
│  [textarea, monospace,      │
│   full height, scrollable]  │
│                             │
│─────────────────────────────│
│  [Cancel]                   │
└─────────────────────────────┘
```
- Textarea: `font-family: monospace`, `white-space: pre`, no spellcheck, no autocorrect.
- Save resolves `{ ok: true, value: { text: string } }`.
- Cancel resolves `{ ok: false, error: "cancelled" }`.
- No timeout (editor is user-paced; a timeout would be surprising).
- `role="dialog"`, `aria-label="Editor"`.

**Return value:** `{ ok: true, value: { text: string } }` or `{ ok: false, error: "cancelled" }`

---

## `notify` — Toast / snackbar

**Surface:** Appears at bottom of screen (above the Footer), stacks upward for multiple toasts. Each toast auto-dismisses after `durationMs` (default 3000ms). Not modal — does not block interaction.

**Layout:**
```
 ──────────────────────────────
  [message text]          [×]
 ──────────────────────────────
```
- Background: `var(--banner-bg)`, text: `var(--banner-fg)`.
- `×` dismisses immediately.
- Slides in from bottom (100ms), fades out on dismiss (150ms).
- For `level: "error"`, use `var(--error-bg)` / `var(--error-fg)`.
- Multiple simultaneous toasts stack with 4px gap; oldest at bottom.
- ARIA: `role="status"` for info/success, `role="alert"` for error.
- No return value needed (fire-and-forget); resolve immediately with `{ ok: true, value: null }`.

---

## `setTitle` — Header title

**Surface:** Updates the `<Header>` component's title text. No visible transition. If `title` is `null`/`undefined`, resets to the session name.

---

## `setWidget` — WidgetSlot

**Surface:** `WidgetSlot` above or below the editor renders an ordered list of extension-provided line entries. Each widget is a `key → { lines: string[], placement: "above" | "below" }` entry. Sorted by key. Plain monospace text, 0.85em, no interactive elements unless the extension registers custom event handlers (v2).

---

## `setStatus` / `setFooter` — Footer entries

**Surface:** Footer Line 3 (optional) shows extension-provided status entries. `setStatus(key, text)` updates one entry; `setFooter(entries)` replaces all. Sorted by key. If empty, Line 3 is hidden.

---

## `setEditorText` — Editor content

**Surface:** Programmatically sets the Editor textarea value. Does not submit. The user can edit before submitting normally.

---

## `setEditorComponent` — Custom editor component

**Surface:** Swaps the standard `<Editor>` for an extension-rendered component (full-width, same slot). Only one custom editor can be active at a time; subsequent calls replace. Pass `null` to restore the standard editor. This is an advanced escape hatch — the extension is responsible for any submit/cancel UX.

> **Note:** `setEditorComponent` requires Phase 8's Editor component refactor to accept a render prop. If Phase 8 has not yet exposed this prop, implement a stub that logs a warning and resolves `{ ok: false, error: "setEditorComponent not yet supported" }`.

---

## `setWorkingMessage` — Working indicator text

**Surface:** Replaces the `WorkingIndicator`'s text line with a custom string. Persists until `setWorkingMessage(null)` or the agent turn ends (`agent_end` event). Does not affect the spinner animation.

---

## `open_url` — Open external URL (PiDroid addition)

**Surface:** No visible dialog. Calls `invoke("open_url", { url })` to open the URL in the device's default browser. Resolves immediately with `{ ok: true, value: null }` on success or `{ ok: false, error: string }` on failure.

---

## Accessibility checklist (all dialogs)

- [ ] `aria-modal="true"` on overlay containers
- [ ] Focus trapped inside open modals (Tab cycles within)
- [ ] First focusable element receives focus on open
- [ ] Escape key closes non-blocking overlays
- [ ] Touch targets ≥ 44×44 px
- [ ] Colour contrast ≥ 4.5:1 for text

---

## Timeout UX (all methods that support it)

When `timeoutMs` is provided:
- A progress bar appears below the dialog content.
- The bar drains from 100% → 0% linearly over `timeoutMs` milliseconds.
- On reaching 0%, the method auto-resolves with the timeout result (see per-method spec above).
- The bar uses `var(--accent)` colour at ≥ 30% remaining, `var(--warn)` at < 30%. (Token name is `--warn`, not `--warning` — see `docs/ux/phase-8-chatview-design.md` §3.)
- If the user acts before timeout, the timer is cancelled.
```

- [ ] **Step 2: Create the `docs/ux/` directory and verify the file was written**

```bash
ls /home/gary/mydata/code/personal/pidroid/docs/ux/
```

Expected: `phase-9-extension-ui-design.md`

- [ ] **Step 3: Commit**

```bash
git add docs/ux/phase-9-extension-ui-design.md
git commit -m "docs(phase-9): UX design artifact for ExtensionUIHost full method set"
```

---

## Task 2: `confirm` — Alert Dialog

**Files:**
- Create: `src/ui/ConfirmDialog.tsx`
- Modify: `src/pi-rpc/types.ts` (add `ConfirmParams`)
- Modify: `src/ui/extension-ui-handlers.ts` (add `handleConfirm`)
- Modify: `src/ui/ExtensionUIHost.tsx` (add `confirm` case)
- Create: `tests/extension-ui-confirm.test.ts`
- Create: `tests/e2e/extension-ui-confirm.spec.ts`

- [ ] **Step 1: Add `ConfirmParams` to `src/pi-rpc/types.ts`**

In `src/pi-rpc/types.ts`, replace the `ExtensionUIMethod` comment block and add the new type. First, expand the `ExtensionUIMethod` union:

```typescript
export type ExtensionUIMethod =
  | "request_platform_approval"
  | "gate_tool_call"
  | "confirm"
  | "select"
  | "input"
  | "editor"
  | "notify"
  | "setStatus"
  | "setWidget"
  | "setTitle"
  | "setEditorText"
  | "setEditorComponent"
  | "setWorkingMessage"
  | "setFooter"
  | "open_url";
```

Then add the new param type (after `GateToolCallDecision`):

```typescript
export interface ConfirmParams {
  /** Optional heading shown above the message. */
  title?: string;
  /** The question or description to confirm. */
  message: string;
  /** Label for the confirm button (default: "OK"). */
  confirmLabel?: string;
  /** Label for the cancel button (default: "Cancel"). */
  cancelLabel?: string;
  /** Auto-dismiss as cancelled after this many milliseconds. */
  timeoutMs?: number;
}
```

- [ ] **Step 2: Write failing unit tests in `tests/extension-ui-confirm.test.ts`**

```typescript
import { describe, expect, it } from "vitest";
import { handleConfirm } from "../src/ui/extension-ui-handlers";

describe("handleConfirm", () => {
  it("returns confirmed: true when user taps OK", () => {
    const result = handleConfirm({ message: "Delete?" }, "confirm");
    expect(result).toEqual({ ok: true, value: { confirmed: true } });
  });

  it("returns confirmed: false when user cancels", () => {
    const result = handleConfirm({ message: "Delete?" }, "cancel");
    expect(result).toEqual({ ok: true, value: { confirmed: false } });
  });

  it("returns confirmed: false on timeout", () => {
    const result = handleConfirm({ message: "Delete?", timeoutMs: 5000 }, "timeout");
    expect(result).toEqual({ ok: true, value: { confirmed: false } });
  });
});
```

- [ ] **Step 3: Run tests to confirm they fail**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-confirm.test.ts 2>&1 | tail -20
```

Expected: FAIL — `handleConfirm` not found.

- [ ] **Step 4: Implement `handleConfirm` in `src/ui/extension-ui-handlers.ts`**

Add after `handleGateToolCall`:

```typescript
import type { ConfirmParams } from "../pi-rpc/types";

export type ConfirmDecision = "confirm" | "cancel" | "timeout";

/**
 * Handle the outcome of a `confirm` dialog.
 * "confirm" and "cancel" are explicit user taps; "timeout" is auto-dismiss.
 * All three resolve ok:true — the caller checks `confirmed` to branch.
 */
export function handleConfirm(
  _params: ConfirmParams,
  decision: ConfirmDecision,
): UIResult {
  return { ok: true, value: { confirmed: decision === "confirm" } };
}
```

- [ ] **Step 5: Run tests to confirm they pass**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-confirm.test.ts 2>&1 | tail -10
```

Expected: PASS — 3 tests.

- [ ] **Step 6: Create `src/ui/ConfirmDialog.tsx`**

```typescript
import { useEffect, useRef, useState } from "react";
import type { ConfirmParams } from "../pi-rpc/types";
import type { ConfirmDecision } from "./extension-ui-handlers";

interface Props {
  params: ConfirmParams;
  onDecide: (decision: ConfirmDecision) => void;
}

export function ConfirmDialog({ params, onDecide }: Props) {
  const { title, message, confirmLabel = "OK", cancelLabel = "Cancel", timeoutMs } = params;
  const [busy, setBusy] = useState(false);
  // Progress: 1.0 → 0.0 over timeoutMs
  const [progress, setProgress] = useState(1);
  const intervalRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const decidedRef = useRef(false);

  function decide(d: ConfirmDecision) {
    if (decidedRef.current) return;
    decidedRef.current = true;
    if (intervalRef.current) clearInterval(intervalRef.current);
    setBusy(true);
    onDecide(d);
  }

  // Keyboard handler: Enter → confirm, Escape → cancel.
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Enter") decide("confirm");
      if (e.key === "Escape") decide("cancel");
    }
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  });

  // Countdown timer.
  useEffect(() => {
    if (!timeoutMs) return;
    const start = Date.now();
    intervalRef.current = setInterval(() => {
      const elapsed = Date.now() - start;
      const remaining = Math.max(0, 1 - elapsed / timeoutMs);
      setProgress(remaining);
      if (remaining === 0) decide("timeout");
    }, 50);
    return () => { if (intervalRef.current) clearInterval(intervalRef.current); };
  }, [timeoutMs]);

  return (
    <div
      className="extension-ui-overlay"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby={title ? "confirm-title" : undefined}
      aria-describedby="confirm-message"
    >
      <div className="extension-ui-dialog confirm-dialog">
        {title && <h3 id="confirm-title" className="extension-ui-dialog-title">{title}</h3>}
        <p id="confirm-message" className="extension-ui-dialog-message">{message}</p>
        {timeoutMs && (
          <div
            className="extension-ui-timeout-bar"
            style={{ width: `${progress * 100}%`, background: progress < 0.3 ? "var(--warn)" : "var(--accent)" }}
          />
        )}
        <div className="extension-ui-dialog-buttons">
          <button disabled={busy} onClick={() => decide("cancel")}>{cancelLabel}</button>
          <button disabled={busy} className="extension-ui-confirm-btn" onClick={() => decide("confirm")}>{confirmLabel}</button>
        </div>
      </div>
    </div>
  );
}
```

- [ ] **Step 7: Wire `confirm` case into `ExtensionUIHost.tsx`**

Add the import and case to `ExtensionUIHost.tsx`:

```typescript
import { ConfirmDialog } from "./ConfirmDialog";
import { handleConfirm, handleGateToolCall, handlePlatformApproval, type ConfirmDecision, type UIResult } from "./extension-ui-handlers";
import type { ConfirmParams } from "../pi-rpc/types";
```

Add in the `switch`:

```typescript
    case "confirm": {
      const params = head.params as ConfirmParams;
      return (
        <ConfirmDialog
          params={params}
          onDecide={(decision: ConfirmDecision) => pop(handleConfirm(params, decision))}
        />
      );
    }
```

- [ ] **Step 8: Run full unit suite to confirm nothing regressed**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -15
```

Expected: all tests pass, including new confirm tests.

- [ ] **Step 9: Create Playwright E2E test `tests/e2e/extension-ui-confirm.spec.ts`**

```typescript
/**
 * Playwright E2E: confirm dialog — extension calls ctx.ui.confirm(), user
 * taps OK or Cancel, response flows back to the extension.
 *
 * Strategy: use __pidroidTest.fireExtensionUIRequest to synthesise an
 * extension_ui_request event on the running PiRpcClient. The real
 * ExtensionUIHost component renders, user interacts, and the response
 * flows through the real client.send(extension_ui_response) path back
 * to the (mocked) worker.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("confirm dialog — OK resolves confirmed: true", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Inject a synthetic extension_ui_request for "confirm".
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-confirm-1", "confirm", {
      title: "Confirm action",
      message: "Are you sure you want to proceed?",
    });
  });

  // Dialog should appear.
  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  await expect(dialog).toContainText("Are you sure you want to proceed?");
  await expect(dialog).toContainText("Confirm action");

  // Click OK.
  await dialog.getByRole("button", { name: "OK" }).click();

  // Dialog should disappear.
  await expect(dialog).not.toBeVisible({ timeout: 3_000 });

  // The response sent to the worker should contain confirmed: true.
  const calls = await page.evaluate(() => window.__pidroidTauriCalls ?? []);
  // The response is posted via postMessage to the worker, not a Tauri call,
  // so we verify via the test seam's captured responses instead.
  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-confirm-1"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { confirmed: true } });
});

test("confirm dialog — Cancel resolves confirmed: false", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-confirm-2", "confirm", {
      message: "Proceed?",
      cancelLabel: "No",
      confirmLabel: "Yes",
    });
  });

  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  await dialog.getByRole("button", { name: "No" }).click();
  await expect(dialog).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-confirm-2"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { confirmed: false } });
});

test("confirm dialog — timeout auto-resolves confirmed: false", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-confirm-3", "confirm", {
      message: "Quick question",
      timeoutMs: 300,
    });
  });

  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  // Wait for auto-dismiss (300ms + buffer).
  await expect(dialog).not.toBeVisible({ timeout: 2_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-confirm-3"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { confirmed: false } });
});
```

> **Note:** The `fireExtensionUIRequest` and `getLastExtensionUIResponse` helpers on `window.__pidroidTest` do not yet exist. Task 2 also requires adding them to `src/test-seam.ts`. See Step 10.

- [ ] **Step 10: Add `fireExtensionUIRequest` and `getLastExtensionUIResponse` to `src/test-seam.ts`**

Read `src/test-seam.ts` to find the existing seam shape, then add:

```typescript
// In the test seam's window.__pidroidTest object:

/** Captured extension_ui_response results, keyed by requestId.
 *  Set by the intercept installed in fireExtensionUIRequest. */
const _extUIResponses = new Map<string, unknown>();

fireExtensionUIRequest(requestId: string, method: string, params: unknown): void {
  // Capture the response by monkey-patching client.send for this one call.
  const origSend = (window as any).__pidroidClient?.send?.bind((window as any).__pidroidClient);
  if (origSend) {
    (window as any).__pidroidClient.send = (cmd: any) => {
      if (cmd.type === "extension_ui_response" && cmd.requestId === requestId) {
        _extUIResponses.set(requestId, cmd.result);
        (window as any).__pidroidClient.send = origSend; // restore
      }
      return origSend(cmd);
    };
  }
  // Fire the synthetic event.
  (window as any).__pidroidClient?._dispatchEventForTesting({
    type: "extension_ui_request",
    requestId,
    method,
    params,
  });
},

getLastExtensionUIResponse(requestId: string): unknown {
  return _extUIResponses.get(requestId) ?? null;
},
```

> This requires `window.__pidroidClient` to be set in `src/test-seam.ts` (expose the `PiRpcClient` instance). If that exposure doesn't exist, add it in `App.tsx` alongside `window.__pidroidTest`.

- [ ] **Step 11: Run E2E tests**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e -- --grep "confirm dialog" 2>&1 | tail -20
```

Expected: 3 tests pass.

- [ ] **Step 12: Commit**

```bash
git add src/pi-rpc/types.ts src/ui/ConfirmDialog.tsx src/ui/extension-ui-handlers.ts src/ui/ExtensionUIHost.tsx src/test-seam.ts tests/extension-ui-confirm.test.ts tests/e2e/extension-ui-confirm.spec.ts
git commit -m "feat(phase-9): implement confirm dialog for ExtensionUIHost"
```

---

## Task 3: `select` — Bottom Sheet

**Files:**
- Create: `src/ui/SelectSheet.tsx`
- Modify: `src/pi-rpc/types.ts` (add `SelectParams`)
- Modify: `src/ui/extension-ui-handlers.ts` (add `handleSelect`)
- Modify: `src/ui/ExtensionUIHost.tsx` (add `select` case)
- Create: `tests/extension-ui-select.test.ts`
- Create: `tests/e2e/extension-ui-select.spec.ts`

- [ ] **Step 1: Add `SelectParams` to `src/pi-rpc/types.ts`**

```typescript
export interface SelectParams {
  /** Optional heading shown at the top of the sheet. */
  title?: string;
  /** The list of option labels the user can choose from. */
  options: string[];
  /** Auto-dismiss with no selection after this many milliseconds. */
  timeoutMs?: number;
}
```

- [ ] **Step 2: Write failing unit tests in `tests/extension-ui-select.test.ts`**

```typescript
import { describe, expect, it } from "vitest";
import { handleSelect } from "../src/ui/extension-ui-handlers";

describe("handleSelect", () => {
  const params = { options: ["Apple", "Banana", "Cherry"] };

  it("returns index and label when user picks an option", () => {
    const result = handleSelect(params, { type: "pick", index: 1 });
    expect(result).toEqual({ ok: true, value: { index: 1, label: "Banana" } });
  });

  it("returns error when user dismisses", () => {
    const result = handleSelect(params, { type: "dismiss" });
    expect(result).toEqual({ ok: false, error: "dismissed" });
  });

  it("returns error on timeout", () => {
    const result = handleSelect({ ...params, timeoutMs: 3000 }, { type: "timeout" });
    expect(result).toEqual({ ok: false, error: "timeout" });
  });
});
```

- [ ] **Step 3: Run tests to confirm they fail**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-select.test.ts 2>&1 | tail -10
```

Expected: FAIL — `handleSelect` not found.

- [ ] **Step 4: Implement `handleSelect` in `src/ui/extension-ui-handlers.ts`**

```typescript
import type { SelectParams } from "../pi-rpc/types";

export type SelectDecision =
  | { type: "pick"; index: number }
  | { type: "dismiss" }
  | { type: "timeout" };

export function handleSelect(params: SelectParams, decision: SelectDecision): UIResult {
  if (decision.type === "pick") {
    return { ok: true, value: { index: decision.index, label: params.options[decision.index] } };
  }
  if (decision.type === "timeout") {
    return { ok: false, error: "timeout" };
  }
  return { ok: false, error: "dismissed" };
}
```

- [ ] **Step 5: Run tests to confirm they pass**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-select.test.ts 2>&1 | tail -10
```

Expected: PASS — 3 tests.

- [ ] **Step 6: Create `src/ui/SelectSheet.tsx`**

```typescript
import { useEffect, useRef, useState } from "react";
import type { SelectParams } from "../pi-rpc/types";
import type { SelectDecision } from "./extension-ui-handlers";

interface Props {
  params: SelectParams;
  onDecide: (decision: SelectDecision) => void;
}

export function SelectSheet({ params, onDecide }: Props) {
  const { title, options, timeoutMs } = params;
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState(1);
  const decidedRef = useRef(false);
  const intervalRef = useRef<ReturnType<typeof setInterval> | null>(null);

  function decide(d: SelectDecision) {
    if (decidedRef.current) return;
    decidedRef.current = true;
    if (intervalRef.current) clearInterval(intervalRef.current);
    setBusy(true);
    onDecide(d);
  }

  useEffect(() => {
    if (!timeoutMs) return;
    const start = Date.now();
    intervalRef.current = setInterval(() => {
      const elapsed = Date.now() - start;
      const remaining = Math.max(0, 1 - elapsed / timeoutMs);
      setProgress(remaining);
      if (remaining === 0) decide({ type: "timeout" });
    }, 50);
    return () => { if (intervalRef.current) clearInterval(intervalRef.current); };
  }, [timeoutMs]);

  return (
    <>
      {/* Backdrop */}
      <div
        className="extension-ui-overlay-backdrop"
        onClick={() => decide({ type: "dismiss" })}
        aria-hidden="true"
      />
      <div className="extension-ui-bottom-sheet select-sheet" role="dialog" aria-modal="true">
        <div className="extension-ui-sheet-handle" aria-hidden="true" />
        {title && <h3 className="extension-ui-sheet-title">{title}</h3>}
        {timeoutMs && (
          <div
            className="extension-ui-timeout-bar"
            style={{ width: `${progress * 100}%`, background: progress < 0.3 ? "var(--warn)" : "var(--accent)" }}
          />
        )}
        <ul role="listbox" className="select-sheet-options" aria-label={title ?? "Select an option"}>
          {options.map((label, index) => (
            <li
              key={index}
              role="option"
              aria-selected={false}
              className="select-sheet-option"
              onClick={() => !busy && decide({ type: "pick", index })}
              onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); !busy && decide({ type: "pick", index }); } }}
              tabIndex={0}
            >
              {label}
            </li>
          ))}
        </ul>
        <div className="extension-ui-sheet-footer">
          <button disabled={busy} onClick={() => decide({ type: "dismiss" })}>Cancel</button>
        </div>
      </div>
    </>
  );
}
```

- [ ] **Step 7: Wire `select` case into `ExtensionUIHost.tsx`**

```typescript
import { SelectSheet } from "./SelectSheet";
import type { SelectParams } from "../pi-rpc/types";
import type { SelectDecision } from "./extension-ui-handlers";
```

```typescript
    case "select": {
      const params = head.params as SelectParams;
      return (
        <SelectSheet
          params={params}
          onDecide={(decision: SelectDecision) => pop(handleSelect(params, decision))}
        />
      );
    }
```

- [ ] **Step 8: Run full unit suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -15
```

Expected: all pass.

- [ ] **Step 9: Create Playwright E2E test `tests/e2e/extension-ui-select.spec.ts`**

```typescript
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("select sheet — picks option by index", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-select-1", "select", {
      title: "Pick a fruit",
      options: ["Apple", "Banana", "Cherry"],
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "Pick a fruit" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await expect(sheet).toContainText("Apple");
  await expect(sheet).toContainText("Banana");
  await expect(sheet).toContainText("Cherry");

  await sheet.getByRole("option", { name: "Banana" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-select-1"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { index: 1, label: "Banana" } });
});

test("select sheet — Cancel returns dismissed error", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-select-2", "select", {
      options: ["X", "Y"],
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "X" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await sheet.getByRole("button", { name: "Cancel" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-select-2"),
  );
  expect(lastResponse).toEqual({ ok: false, error: "dismissed" });
});
```

- [ ] **Step 10: Run E2E tests**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e -- --grep "select sheet" 2>&1 | tail -20
```

Expected: 2 tests pass.

- [ ] **Step 11: Commit**

```bash
git add src/pi-rpc/types.ts src/ui/SelectSheet.tsx src/ui/extension-ui-handlers.ts src/ui/ExtensionUIHost.tsx tests/extension-ui-select.test.ts tests/e2e/extension-ui-select.spec.ts
git commit -m "feat(phase-9): implement select bottom sheet for ExtensionUIHost"
```

---

## Task 4: `input`, `notify`, `open_url`

**Files:**
- Create: `src/ui/InputSheet.tsx`
- Create: `src/ui/Toast.tsx`
- Modify: `src/pi-rpc/types.ts` (add `InputParams`, `NotifyParams`, `OpenUrlParams`)
- Modify: `src/ui/extension-ui-handlers.ts` (add `handleInput`, `handleNotify`, `handleOpenUrl`)
- Modify: `src/ui/ExtensionUIHost.tsx` (add three cases + Toast state)
- Modify: `tests/e2e/fixtures/tauri-mock.ts` (add `open_url` handler)
- Create: `tests/extension-ui-input-notify.test.ts`
- Create: `tests/e2e/extension-ui-input-notify.spec.ts`

- [ ] **Step 1: Add param types to `src/pi-rpc/types.ts`**

```typescript
export interface InputParams {
  /** Optional heading. */
  title?: string;
  /** Placeholder text shown in the empty input. */
  placeholder?: string;
  /** Pre-filled default value. */
  defaultValue?: string;
  /** If true, textarea expands to multiple lines. */
  multiline?: boolean;
  /** If true, Submit is disabled when the input is empty. */
  required?: boolean;
  /** Auto-dismiss as cancelled after this many milliseconds. */
  timeoutMs?: number;
}

export type NotifyLevel = "info" | "success" | "error";

export interface NotifyParams {
  /** The message to show. */
  message: string;
  /** Severity; affects background colour. Default: "info". */
  level?: NotifyLevel;
  /** Duration in milliseconds before auto-dismiss. Default: 3000. */
  durationMs?: number;
}

export interface OpenUrlParams {
  /** The URL to open in the device's default browser. */
  url: string;
}
```

- [ ] **Step 2: Write failing unit tests in `tests/extension-ui-input-notify.test.ts`**

```typescript
import { describe, expect, it, vi } from "vitest";
import { handleInput, handleNotify, handleOpenUrl } from "../src/ui/extension-ui-handlers";

describe("handleInput", () => {
  it("returns text when user submits", () => {
    const result = handleInput({ placeholder: "Enter name" }, { type: "submit", text: "Alice" });
    expect(result).toEqual({ ok: true, value: { text: "Alice" } });
  });

  it("returns error on cancel", () => {
    const result = handleInput({}, { type: "cancel" });
    expect(result).toEqual({ ok: false, error: "cancelled" });
  });

  it("returns error on timeout", () => {
    const result = handleInput({ timeoutMs: 1000 }, { type: "timeout" });
    expect(result).toEqual({ ok: false, error: "timeout" });
  });
});

describe("handleNotify", () => {
  it("resolves immediately with ok: true", () => {
    const result = handleNotify({ message: "Done!" });
    expect(result).toEqual({ ok: true, value: null });
  });
});

describe("handleOpenUrl", () => {
  it("calls invoke('open_url') and resolves ok: true", async () => {
    const invokeFn = vi.fn(async () => null);
    const result = await handleOpenUrl({ url: "https://example.com" }, invokeFn as any);
    expect(invokeFn).toHaveBeenCalledWith("open_url", { url: "https://example.com" });
    expect(result).toEqual({ ok: true, value: null });
  });

  it("resolves ok: false when invoke throws", async () => {
    const invokeFn = vi.fn(async () => { throw new Error("not allowed"); });
    const result = await handleOpenUrl({ url: "https://example.com" }, invokeFn as any);
    expect(result).toEqual({ ok: false, error: "Error: not allowed" });
  });
});
```

- [ ] **Step 3: Run tests to confirm they fail**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-input-notify.test.ts 2>&1 | tail -10
```

Expected: FAIL — handler functions not found.

- [ ] **Step 4: Implement handlers in `src/ui/extension-ui-handlers.ts`**

```typescript
import type { InputParams, NotifyParams, OpenUrlParams } from "../pi-rpc/types";

export type InputDecision =
  | { type: "submit"; text: string }
  | { type: "cancel" }
  | { type: "timeout" };

export function handleInput(_params: InputParams, decision: InputDecision): UIResult {
  if (decision.type === "submit") return { ok: true, value: { text: decision.text } };
  if (decision.type === "timeout") return { ok: false, error: "timeout" };
  return { ok: false, error: "cancelled" };
}

/** notify is fire-and-forget: resolve immediately so the agent isn't blocked. */
export function handleNotify(_params: NotifyParams): UIResult {
  return { ok: true, value: null };
}

export async function handleOpenUrl(
  params: OpenUrlParams,
  invokeFn: typeof invoke = invoke,
): Promise<UIResult> {
  try {
    await invokeFn("open_url", { url: params.url });
    return { ok: true, value: null };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}
```

- [ ] **Step 5: Run tests to confirm they pass**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-input-notify.test.ts 2>&1 | tail -10
```

Expected: PASS — 6 tests.

- [ ] **Step 6: Create `src/ui/InputSheet.tsx`**

```typescript
import { useEffect, useRef, useState } from "react";
import type { InputParams } from "../pi-rpc/types";
import type { InputDecision } from "./extension-ui-handlers";

interface Props {
  params: InputParams;
  onDecide: (decision: InputDecision) => void;
}

export function InputSheet({ params, onDecide }: Props) {
  const { title, placeholder, defaultValue = "", multiline, required, timeoutMs } = params;
  const [text, setText] = useState(defaultValue);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState(1);
  const decidedRef = useRef(false);
  const intervalRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | HTMLInputElement | null>(null);

  useEffect(() => { inputRef.current?.focus(); }, []);

  function decide(d: InputDecision) {
    if (decidedRef.current) return;
    decidedRef.current = true;
    if (intervalRef.current) clearInterval(intervalRef.current);
    setBusy(true);
    onDecide(d);
  }

  useEffect(() => {
    if (!timeoutMs) return;
    const start = Date.now();
    intervalRef.current = setInterval(() => {
      const elapsed = Date.now() - start;
      const remaining = Math.max(0, 1 - elapsed / timeoutMs);
      setProgress(remaining);
      if (remaining === 0) decide({ type: "timeout" });
    }, 50);
    return () => { if (intervalRef.current) clearInterval(intervalRef.current); };
  }, [timeoutMs]);

  const canSubmit = !required || text.length > 0;

  return (
    <>
      <div
        className="extension-ui-overlay-backdrop"
        onClick={() => decide({ type: "cancel" })}
        aria-hidden="true"
      />
      <div className="extension-ui-bottom-sheet input-sheet" role="dialog" aria-modal="true">
        <div className="extension-ui-sheet-handle" aria-hidden="true" />
        {title && <h3 className="extension-ui-sheet-title">{title}</h3>}
        {timeoutMs && (
          <div
            className="extension-ui-timeout-bar"
            style={{ width: `${progress * 100}%`, background: progress < 0.3 ? "var(--warn)" : "var(--accent)" }}
          />
        )}
        {multiline ? (
          <textarea
            ref={inputRef as React.RefObject<HTMLTextAreaElement>}
            className="input-sheet-textarea"
            placeholder={placeholder}
            value={text}
            onChange={(e) => setText(e.target.value)}
            disabled={busy}
            rows={4}
            autoComplete="off"
            spellCheck={false}
          />
        ) : (
          <input
            ref={inputRef as React.RefObject<HTMLInputElement>}
            className="input-sheet-input"
            type="text"
            placeholder={placeholder}
            value={text}
            onChange={(e) => setText(e.target.value)}
            disabled={busy}
            autoComplete="off"
            spellCheck={false}
            onKeyDown={(e) => { if (e.key === "Enter" && canSubmit) decide({ type: "submit", text }); if (e.key === "Escape") decide({ type: "cancel" }); }}
          />
        )}
        <div className="extension-ui-sheet-footer">
          <button disabled={busy} onClick={() => decide({ type: "cancel" })}>Cancel</button>
          <button
            disabled={busy || !canSubmit}
            className="extension-ui-confirm-btn"
            onClick={() => decide({ type: "submit", text })}
          >
            Submit
          </button>
        </div>
      </div>
    </>
  );
}
```

- [ ] **Step 7: Create `src/ui/Toast.tsx`**

```typescript
import { useEffect, useState } from "react";
import type { NotifyParams } from "../pi-rpc/types";

export interface ToastEntry {
  id: string;
  params: NotifyParams;
}

interface Props {
  toasts: ToastEntry[];
  onDismiss: (id: string) => void;
}

export function ToastStack({ toasts, onDismiss }: Props) {
  if (toasts.length === 0) return null;
  return (
    <div className="toast-stack" aria-live="polite">
      {toasts.map((t) => (
        <ToastItem key={t.id} entry={t} onDismiss={onDismiss} />
      ))}
    </div>
  );
}

function ToastItem({ entry, onDismiss }: { entry: ToastEntry; onDismiss: (id: string) => void }) {
  const { id, params } = entry;
  const { message, level = "info", durationMs = 3000 } = params;

  useEffect(() => {
    const timer = setTimeout(() => onDismiss(id), durationMs);
    return () => clearTimeout(timer);
  }, [id, durationMs, onDismiss]);

  return (
    <div
      className={`toast-item toast-${level}`}
      role={level === "error" ? "alert" : "status"}
    >
      <span className="toast-message">{message}</span>
      <button
        className="toast-dismiss"
        aria-label="Dismiss"
        onClick={() => onDismiss(id)}
      >×</button>
    </div>
  );
}
```

- [ ] **Step 8: Wire `input`, `notify`, `open_url` cases into `ExtensionUIHost.tsx`**

`notify` is non-blocking: the component resolves immediately and adds an entry to a toast stack managed by local state.

```typescript
import { useState } from "react";
import { InputSheet } from "./InputSheet";
import { ToastStack, type ToastEntry } from "./Toast";
import { handleInput, handleNotify, handleOpenUrl, /* existing */ } from "./extension-ui-handlers";
import type { InputParams, NotifyParams, OpenUrlParams } from "../pi-rpc/types";
import type { InputDecision } from "./extension-ui-handlers";
```

In `ExtensionUIHost`, add toast state:

```typescript
const [toasts, setToasts] = useState<ToastEntry[]>([]);

function dismissToast(id: string) {
  setToasts((prev) => prev.filter((t) => t.id !== id));
}
```

Add switch cases:

```typescript
    case "input": {
      const params = head.params as InputParams;
      return (
        <>
          <ToastStack toasts={toasts} onDismiss={dismissToast} />
          <InputSheet
            params={params}
            onDecide={(decision: InputDecision) => pop(handleInput(params, decision))}
          />
        </>
      );
    }
```

`notify` must resolve immediately (non-blocking), then queue itself and allow the next queued item to render. Add a `useEffect` in the dispatch:

```typescript
    case "notify": {
      const params = head.params as NotifyParams;
      // Fire-and-forget: resolve synchronously, queue toast for display.
      // We can't use useEffect inside a switch, so resolve and push to toast
      // state before returning null (the queue will advance).
      const result = handleNotify(params);
      const toastId = `toast-${Date.now()}-${Math.random().toString(36).slice(2)}`;
      // Schedule toast addition and resolution together.
      // Use a microtask so React can flush the pop() before re-rendering.
      Promise.resolve().then(() => {
        setToasts((prev) => [...prev, { id: toastId, params }]);
        pop(result);
      });
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "open_url": {
      const params = head.params as OpenUrlParams;
      // Non-interactive: invoke and resolve without rendering anything.
      Promise.resolve().then(async () => {
        pop(await handleOpenUrl(params));
      });
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
```

Update the `null` return at the top to always render the toast stack:

```typescript
  if (queue.length === 0) return toasts.length > 0 ? <ToastStack toasts={toasts} onDismiss={dismissToast} /> : null;
```

- [ ] **Step 9: Add `open_url` to `tests/e2e/fixtures/tauri-mock.ts`**

In the `switch (cmd)` block of `tauriMockInitScript`, add:

```typescript
      case "open_url":
        // Record the call; return null (no real browser open in tests).
        return null;
```

- [ ] **Step 10: Run full unit suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -15
```

Expected: all pass.

- [ ] **Step 11: Create Playwright E2E test `tests/e2e/extension-ui-input-notify.spec.ts`**

```typescript
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("input sheet — submits text", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-input-1", "input", {
      title: "Enter a name",
      placeholder: "Your name",
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "Enter a name" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await sheet.locator("input").fill("Alice");
  await sheet.getByRole("button", { name: "Submit" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-input-1"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { text: "Alice" } });
});

test("notify toast — appears and auto-dismisses", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-notify-1", "notify", {
      message: "File saved successfully",
      level: "success",
      durationMs: 400,
    });
  });

  // Toast should appear.
  const toast = page.locator('[role="status"]').filter({ hasText: "File saved successfully" });
  await expect(toast).toBeVisible({ timeout: 3_000 });

  // Auto-dismiss after 400ms + buffer.
  await expect(toast).not.toBeVisible({ timeout: 2_000 });
});

test("notify toast — manual dismiss with × button", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-notify-2", "notify", {
      message: "Background task running",
      durationMs: 10_000, // long enough it won't auto-dismiss
    });
  });

  const toast = page.locator('[role="status"]').filter({ hasText: "Background task running" });
  await expect(toast).toBeVisible({ timeout: 3_000 });
  await toast.getByRole("button", { name: "Dismiss" }).click();
  await expect(toast).not.toBeVisible({ timeout: 1_000 });
});

test("open_url — resolves ok without UI", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-openurl-1", "open_url", {
      url: "https://example.com",
    });
  });

  // No dialog appears.
  const dialog = page.locator('[role="dialog"]');
  await expect(dialog).not.toBeVisible({ timeout: 1_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-openurl-1"),
  );
  expect((lastResponse as any)?.ok).toBe(true);
});
```

- [ ] **Step 12: Run E2E tests**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e -- --grep "input sheet|notify toast|open_url" 2>&1 | tail -20
```

Expected: 4 tests pass.

- [ ] **Step 13: Commit**

```bash
git add src/pi-rpc/types.ts src/ui/InputSheet.tsx src/ui/Toast.tsx src/ui/extension-ui-handlers.ts src/ui/ExtensionUIHost.tsx tests/e2e/fixtures/tauri-mock.ts tests/extension-ui-input-notify.test.ts tests/e2e/extension-ui-input-notify.spec.ts
git commit -m "feat(phase-9): implement input, notify, and open_url for ExtensionUIHost"
```

---

## Task 5: `editor` — Full-Screen Monospace Editor

> **Prerequisite:** Phase 8 is NOT required for `editor`. This method creates a standalone full-screen overlay — it does not depend on the Phase 8 `Editor` component.

**Files:**
- Create: `src/ui/EditorOverlay.tsx`
- Modify: `src/pi-rpc/types.ts` (add `EditorParams`)
- Modify: `src/ui/extension-ui-handlers.ts` (add `handleEditor`)
- Modify: `src/ui/ExtensionUIHost.tsx` (add `editor` case)
- Create: `tests/extension-ui-editor.test.ts`
- Create: `tests/e2e/extension-ui-editor.spec.ts`

- [ ] **Step 1: Add `EditorParams` to `src/pi-rpc/types.ts`**

```typescript
export interface EditorParams {
  /** Optional title shown in the top bar (e.g. filename). */
  title?: string;
  /** Initial content of the editor. */
  initialText?: string;
  /** Language hint for syntax colouring (no-op in v1; reserved for Phase 10+). */
  language?: string;
}
```

- [ ] **Step 2: Write failing unit tests in `tests/extension-ui-editor.test.ts`**

```typescript
import { describe, expect, it } from "vitest";
import { handleEditor } from "../src/ui/extension-ui-handlers";

describe("handleEditor", () => {
  it("returns saved text on save", () => {
    const result = handleEditor({ initialText: "hello" }, { type: "save", text: "hello world" });
    expect(result).toEqual({ ok: true, value: { text: "hello world" } });
  });

  it("returns error on cancel", () => {
    const result = handleEditor({}, { type: "cancel" });
    expect(result).toEqual({ ok: false, error: "cancelled" });
  });
});
```

- [ ] **Step 3: Run tests to confirm they fail**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-editor.test.ts 2>&1 | tail -10
```

Expected: FAIL.

- [ ] **Step 4: Implement `handleEditor` in `src/ui/extension-ui-handlers.ts`**

```typescript
import type { EditorParams } from "../pi-rpc/types";

export type EditorDecision =
  | { type: "save"; text: string }
  | { type: "cancel" };

export function handleEditor(_params: EditorParams, decision: EditorDecision): UIResult {
  if (decision.type === "save") return { ok: true, value: { text: decision.text } };
  return { ok: false, error: "cancelled" };
}
```

- [ ] **Step 5: Run tests to confirm they pass**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-editor.test.ts 2>&1 | tail -10
```

Expected: PASS — 2 tests.

- [ ] **Step 6: Create `src/ui/EditorOverlay.tsx`**

```typescript
import { useState } from "react";
import type { EditorParams } from "../pi-rpc/types";
import type { EditorDecision } from "./extension-ui-handlers";

interface Props {
  params: EditorParams;
  onDecide: (decision: EditorDecision) => void;
}

export function EditorOverlay({ params, onDecide }: Props) {
  const { title, initialText = "" } = params;
  const [text, setText] = useState(initialText);
  const [busy, setBusy] = useState(false);

  function decide(d: EditorDecision) {
    setBusy(true);
    onDecide(d);
  }

  return (
    <div className="extension-ui-fullscreen editor-overlay" role="dialog" aria-modal="true" aria-label="Editor">
      <div className="editor-overlay-topbar">
        <span className="editor-overlay-title">{title ?? "Editor"}</span>
        <button
          disabled={busy}
          className="extension-ui-confirm-btn"
          onClick={() => decide({ type: "save", text })}
        >
          Save
        </button>
      </div>
      <textarea
        className="editor-overlay-textarea"
        value={text}
        onChange={(e) => setText(e.target.value)}
        disabled={busy}
        spellCheck={false}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
      />
      <div className="editor-overlay-footer">
        <button disabled={busy} onClick={() => decide({ type: "cancel" })}>Cancel</button>
      </div>
    </div>
  );
}
```

- [ ] **Step 7: Wire `editor` case into `ExtensionUIHost.tsx`**

```typescript
import { EditorOverlay } from "./EditorOverlay";
import type { EditorParams } from "../pi-rpc/types";
import type { EditorDecision } from "./extension-ui-handlers";
```

```typescript
    case "editor": {
      const params = head.params as EditorParams;
      return (
        <>
          <ToastStack toasts={toasts} onDismiss={dismissToast} />
          <EditorOverlay
            params={params}
            onDecide={(decision: EditorDecision) => pop(handleEditor(params, decision))}
          />
        </>
      );
    }
```

- [ ] **Step 8: Run full unit suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -15
```

Expected: all pass.

- [ ] **Step 9: Create Playwright E2E test `tests/e2e/extension-ui-editor.spec.ts`**

```typescript
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("editor overlay — saves edited content", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-editor-1", "editor", {
      title: "my-script.sh",
      initialText: "#!/bin/bash\necho hello",
    });
  });

  const overlay = page.locator('[role="dialog"][aria-label="Editor"]');
  await expect(overlay).toBeVisible({ timeout: 3_000 });
  await expect(overlay).toContainText("my-script.sh");

  const textarea = overlay.locator("textarea");
  await expect(textarea).toHaveValue("#!/bin/bash\necho hello");
  await textarea.fill("#!/bin/bash\necho goodbye");
  await overlay.getByRole("button", { name: "Save" }).click();
  await expect(overlay).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-editor-1"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { text: "#!/bin/bash\necho goodbye" } });
});

test("editor overlay — cancel returns error", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-editor-2", "editor", { initialText: "draft" });
  });

  const overlay = page.locator('[role="dialog"][aria-label="Editor"]');
  await expect(overlay).toBeVisible({ timeout: 3_000 });
  await overlay.getByRole("button", { name: "Cancel" }).click();
  await expect(overlay).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-editor-2"),
  );
  expect(lastResponse).toEqual({ ok: false, error: "cancelled" });
});
```

- [ ] **Step 10: Run E2E tests**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e -- --grep "editor overlay" 2>&1 | tail -20
```

Expected: 2 tests pass.

- [ ] **Step 11: Commit**

```bash
git add src/pi-rpc/types.ts src/ui/EditorOverlay.tsx src/ui/extension-ui-handlers.ts src/ui/ExtensionUIHost.tsx tests/extension-ui-editor.test.ts tests/e2e/extension-ui-editor.spec.ts
git commit -m "feat(phase-9): implement editor full-screen overlay for ExtensionUIHost"
```

---

## Task 6: Phase-8-Dependent Methods — `setTitle`, `setWorkingMessage`, `setStatus`, `setFooter`

> **Prerequisite:** Phase 8's `Header` component (for `setTitle`) and `WorkingIndicator` component (for `setWorkingMessage`) and `Footer` component (for `setStatus`/`setFooter`) must exist in `src/ui/ChatView.tsx` and accept the props defined below. If Phase 8 has not yet landed, implement stubs that log a warning and resolve `{ ok: true, value: null }` (so extensions are not blocked), then replace with the real implementations once Phase 8 components land.

**Files:**
- Modify: `src/pi-rpc/types.ts` (add `SetTitleParams`, `SetWorkingMessageParams`, `SetStatusParams`, `SetFooterParams`)
- Modify: `src/ui/extension-ui-handlers.ts` (add four synchronous handlers)
- Modify: `src/ui/ChatView.tsx` (lift state for title + working message + status/footer entries; pass down to child components or forward via callback props to `ExtensionUIHost`)
- Modify: `src/ui/ExtensionUIHost.tsx` (add four cases; accept setter callbacks as props from `ChatView`)
- Create: `tests/extension-ui-dependent.test.ts`

- [ ] **Step 1: Add param types to `src/pi-rpc/types.ts`**

```typescript
export interface SetTitleParams {
  /** New title string, or null to reset to session name. */
  title: string | null;
}

export interface SetWorkingMessageParams {
  /** Custom working message, or null to restore the default. */
  message: string | null;
}

export interface SetStatusParams {
  /** Stable key identifying the status entry (used for updates and removal). */
  key: string;
  /** Display text, or null to remove the entry. */
  text: string | null;
}

export interface SetFooterParams {
  /** Replace the full set of extension footer entries. Empty array clears all. */
  entries: Array<{ key: string; text: string }>;
}
```

- [ ] **Step 2: Write failing unit tests in `tests/extension-ui-dependent.test.ts`**

```typescript
import { describe, expect, it } from "vitest";
import {
  handleSetTitle,
  handleSetWorkingMessage,
  handleSetStatus,
  handleSetFooter,
} from "../src/ui/extension-ui-handlers";

describe("handleSetTitle", () => {
  it("returns ok: true with the new title", () => {
    const result = handleSetTitle({ title: "My Project" });
    expect(result).toEqual({ ok: true, value: null });
  });

  it("returns ok: true with null title (reset)", () => {
    const result = handleSetTitle({ title: null });
    expect(result).toEqual({ ok: true, value: null });
  });
});

describe("handleSetWorkingMessage", () => {
  it("returns ok: true with a message", () => {
    expect(handleSetWorkingMessage({ message: "Running tests…" })).toEqual({ ok: true, value: null });
  });

  it("returns ok: true with null (restore default)", () => {
    expect(handleSetWorkingMessage({ message: null })).toEqual({ ok: true, value: null });
  });
});

describe("handleSetStatus", () => {
  it("returns ok: true", () => {
    expect(handleSetStatus({ key: "lint", text: "✓ lint" })).toEqual({ ok: true, value: null });
  });
});

describe("handleSetFooter", () => {
  it("returns ok: true", () => {
    expect(handleSetFooter({ entries: [{ key: "a", text: "foo" }] })).toEqual({ ok: true, value: null });
  });
});
```

- [ ] **Step 3: Run tests to confirm they fail**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-dependent.test.ts 2>&1 | tail -10
```

Expected: FAIL.

- [ ] **Step 4: Implement handlers in `src/ui/extension-ui-handlers.ts`**

All four handlers are synchronous state-mutation helpers. The actual state is lifted into `ChatView` and passed as setter callbacks.

```typescript
import type {
  SetTitleParams, SetWorkingMessageParams, SetStatusParams, SetFooterParams
} from "../pi-rpc/types";

/** These handlers don't perform the mutation themselves — they just return ok.
 *  The actual DOM mutation happens in the ExtensionUIHost caller which invokes
 *  the setter callbacks it received from ChatView before calling pop(). */
export function handleSetTitle(_params: SetTitleParams): UIResult {
  return { ok: true, value: null };
}

export function handleSetWorkingMessage(_params: SetWorkingMessageParams): UIResult {
  return { ok: true, value: null };
}

export function handleSetStatus(_params: SetStatusParams): UIResult {
  return { ok: true, value: null };
}

export function handleSetFooter(_params: SetFooterParams): UIResult {
  return { ok: true, value: null };
}
```

- [ ] **Step 5: Run tests to confirm they pass**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-dependent.test.ts 2>&1 | tail -10
```

Expected: PASS — 6 tests.

- [ ] **Step 6: Lift state into `ChatView.tsx` and pass setter callbacks to `ExtensionUIHost`**

In `ChatView.tsx`, add:

```typescript
const [extensionTitle, setExtensionTitle] = useState<string | null>(null);
const [extensionWorkingMessage, setExtensionWorkingMessage] = useState<string | null>(null);
const [extensionStatusEntries, setExtensionStatusEntries] = useState<Map<string, string>>(new Map());
const [extensionFooterEntries, setExtensionFooterEntries] = useState<Array<{ key: string; text: string }>>([]);
```

Pass these as props to `ExtensionUIHost`:

```typescript
<ExtensionUIHost
  client={client}
  onSetTitle={setExtensionTitle}
  onSetWorkingMessage={setExtensionWorkingMessage}
  onSetStatus={(key, text) =>
    setExtensionStatusEntries((prev) => {
      const next = new Map(prev);
      if (text === null) next.delete(key);
      else next.set(key, text);
      return next;
    })
  }
  onSetFooter={(entries) => setExtensionFooterEntries(entries)}
/>
```

Pass the state down to the relevant Phase 8 components once they exist:

```typescript
{/* Phase 8: <Header title={extensionTitle ?? sessionName} model={…} /> */}
{/* Phase 8: <WorkingIndicator message={extensionWorkingMessage} /> */}
{/* Phase 8: <Footer statusEntries={extensionStatusEntries} footerEntries={extensionFooterEntries} … /> */}
```

Update `ExtensionUIHost`'s Props type:

```typescript
interface ExtensionUIHostProps {
  client: PiRpcClient;
  onSetTitle: (title: string | null) => void;
  onSetWorkingMessage: (message: string | null) => void;
  onSetStatus: (key: string, text: string | null) => void;
  onSetFooter: (entries: Array<{ key: string; text: string }>) => void;
}
```

Add the four switch cases:

```typescript
    case "setTitle": {
      const params = head.params as SetTitleParams;
      onSetTitle(params.title);
      pop(handleSetTitle(params));
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setWorkingMessage": {
      const params = head.params as SetWorkingMessageParams;
      onSetWorkingMessage(params.message);
      pop(handleSetWorkingMessage(params));
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setStatus": {
      const params = head.params as SetStatusParams;
      onSetStatus(params.key, params.text);
      pop(handleSetStatus(params));
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setFooter": {
      const params = head.params as SetFooterParams;
      onSetFooter(params.entries);
      pop(handleSetFooter(params));
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
```

- [ ] **Step 7: Run full unit suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -15
```

Expected: all pass.

- [ ] **Step 8: Run E2E suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e 2>&1 | tail -15
```

Expected: all pass. (No new E2E spec for Task 6 because the Phase 8 component surfaces that would show the result are not yet present. The state is lifted and ready; visual regression tests land in Task 9.)

- [ ] **Step 9: Commit**

```bash
git add src/pi-rpc/types.ts src/ui/extension-ui-handlers.ts src/ui/ExtensionUIHost.tsx src/ui/ChatView.tsx tests/extension-ui-dependent.test.ts
git commit -m "feat(phase-9): implement setTitle, setWorkingMessage, setStatus, setFooter — state lifted into ChatView"
```

---

## Task 7: Phase-8-Dependent Methods — `setWidget`, `setEditorText`, `setEditorComponent`

> **Prerequisite:** Phase 8's `WidgetSlot` and `Editor` components. Implement stubs if Phase 8 is not yet complete (same approach as Task 6).

**Files:**
- Modify: `src/pi-rpc/types.ts` (add `SetWidgetParams`, `SetEditorTextParams`, `SetEditorComponentParams`)
- Modify: `src/ui/extension-ui-handlers.ts` (add three handlers)
- Modify: `src/ui/ChatView.tsx` (lift widget state + editor text state)
- Modify: `src/ui/ExtensionUIHost.tsx` (add three cases + new prop callbacks)
- Create: `tests/extension-ui-widget.test.ts`

- [ ] **Step 1: Add param types to `src/pi-rpc/types.ts`**

```typescript
export interface SetWidgetParams {
  /** Stable key for this widget — used to update or remove it. */
  key: string;
  /** Lines of monospace text to display, or null to remove the widget. */
  lines: string[] | null;
  /** Where to render: above the editor or below it. */
  placement: "above" | "below";
}

export interface SetEditorTextParams {
  /** New text content for the editor textarea. Does not submit. */
  text: string;
}

export interface SetEditorComponentParams {
  /**
   * Component source JS (CommonJS module) or null to restore the standard editor.
   * This is an advanced escape hatch — the extension owns the submit/cancel UX.
   * If Phase 8's Editor does not yet support render props, resolve with a warning.
   */
  source: string | null;
}
```

- [ ] **Step 2: Write failing unit tests in `tests/extension-ui-widget.test.ts`**

```typescript
import { describe, expect, it } from "vitest";
import {
  handleSetWidget,
  handleSetEditorText,
  handleSetEditorComponent,
} from "../src/ui/extension-ui-handlers";

describe("handleSetWidget", () => {
  it("returns ok: true for a widget with lines", () => {
    expect(handleSetWidget({ key: "status", lines: ["line 1"], placement: "above" }))
      .toEqual({ ok: true, value: null });
  });

  it("returns ok: true when removing a widget (lines: null)", () => {
    expect(handleSetWidget({ key: "status", lines: null, placement: "below" }))
      .toEqual({ ok: true, value: null });
  });
});

describe("handleSetEditorText", () => {
  it("returns ok: true", () => {
    expect(handleSetEditorText({ text: "new content" })).toEqual({ ok: true, value: null });
  });
});

describe("handleSetEditorComponent", () => {
  it("returns ok: false with warning when source is provided (Phase 8 stub)", () => {
    const result = handleSetEditorComponent({ source: "module.exports = () => null;" });
    expect(result).toEqual({ ok: false, error: "setEditorComponent not yet supported" });
  });

  it("returns ok: true when source is null (restore standard editor)", () => {
    const result = handleSetEditorComponent({ source: null });
    expect(result).toEqual({ ok: true, value: null });
  });
});
```

- [ ] **Step 3: Run tests to confirm they fail**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-widget.test.ts 2>&1 | tail -10
```

Expected: FAIL.

- [ ] **Step 4: Implement handlers in `src/ui/extension-ui-handlers.ts`**

```typescript
import type { SetWidgetParams, SetEditorTextParams, SetEditorComponentParams } from "../pi-rpc/types";

export function handleSetWidget(_params: SetWidgetParams): UIResult {
  return { ok: true, value: null };
}

export function handleSetEditorText(_params: SetEditorTextParams): UIResult {
  return { ok: true, value: null };
}

/**
 * TODO: when Phase 8 exposes a render-prop API on Editor, implement the real
 * setEditorComponent by evaluating `source` via `new Function` and passing
 * the result to the editor's `customComponent` prop.
 */
export function handleSetEditorComponent(params: SetEditorComponentParams): UIResult {
  if (params.source !== null) {
    console.warn("[pidroid] setEditorComponent: not yet supported — Phase 8 Editor render-prop required");
    return { ok: false, error: "setEditorComponent not yet supported" };
  }
  return { ok: true, value: null };
}
```

- [ ] **Step 5: Run tests to confirm they pass**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx vitest run tests/extension-ui-widget.test.ts 2>&1 | tail -10
```

Expected: PASS — 4 tests.

- [ ] **Step 6: Lift widget and editor state into `ChatView.tsx`**

Add:

```typescript
// Keyed by widget key; value: { lines: string[]; placement: "above" | "below" }
const [widgetEntries, setWidgetEntries] = useState<Map<string, { lines: string[]; placement: "above" | "below" }>>(new Map());
const [extensionEditorText, setExtensionEditorText] = useState<string | undefined>(undefined);
```

Pass new setter callbacks to `ExtensionUIHost`:

```typescript
<ExtensionUIHost
  /* … existing props … */
  onSetWidget={(key, lines, placement) =>
    setWidgetEntries((prev) => {
      const next = new Map(prev);
      if (lines === null) next.delete(key);
      else next.set(key, { lines, placement });
      return next;
    })
  }
  onSetEditorText={(text) => setExtensionEditorText(text)}
/>
```

Pass widget + editor state to Phase 8 components:

```typescript
{/* Phase 8: <WidgetSlot placement="above" entries={widgetEntries} /> */}
{/* Phase 8: <Editor … externalText={extensionEditorText} onExternalTextConsumed={() => setExtensionEditorText(undefined)} /> */}
```

- [ ] **Step 7: Update `ExtensionUIHost`'s Props and add switch cases**

New props:

```typescript
interface ExtensionUIHostProps {
  // … existing props …
  onSetWidget: (key: string, lines: string[] | null, placement: "above" | "below") => void;
  onSetEditorText: (text: string) => void;
}
```

Switch cases:

```typescript
    case "setWidget": {
      const params = head.params as SetWidgetParams;
      onSetWidget(params.key, params.lines, params.placement);
      pop(handleSetWidget(params));
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setEditorText": {
      const params = head.params as SetEditorTextParams;
      onSetEditorText(params.text);
      pop(handleSetEditorText(params));
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setEditorComponent": {
      const params = head.params as SetEditorComponentParams;
      pop(handleSetEditorComponent(params));
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
```

- [ ] **Step 8: Run full unit suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -15
```

Expected: all pass.

- [ ] **Step 9: Commit**

```bash
git add src/pi-rpc/types.ts src/ui/extension-ui-handlers.ts src/ui/ExtensionUIHost.tsx src/ui/ChatView.tsx tests/extension-ui-widget.test.ts
git commit -m "feat(phase-9): implement setWidget, setEditorText, setEditorComponent — stubs + state lifted"
```

---

## Task 8: UX Review

**Goal:** Cross-cutting consistency check across all nine new dialogs/sheets/toasts before writing journey tests.

**Files:**
- Modify (fix): any of `ConfirmDialog.tsx`, `SelectSheet.tsx`, `InputSheet.tsx`, `EditorOverlay.tsx`, `Toast.tsx` based on findings.
- Modify (fix): `src/ui/ExtensionUIHost.tsx` if queue ordering is wrong.

- [ ] **Step 1: Review all new components against the UX design doc**

Open `docs/ux/phase-9-extension-ui-design.md` and check each item:

1. **`ConfirmDialog`** — progress bar present and uses correct CSS vars? Keyboard: Enter → confirm, Escape → cancel? Both wired in `useEffect`?
2. **`SelectSheet`** — slide-up CSS class (`extension-ui-bottom-sheet`) present? Backdrop renders as a sibling, not a child? `role="listbox"` + `role="option"` on the list? Max-height 60vh via CSS?
3. **`InputSheet`** — `inputRef.current?.focus()` in `useEffect`? `required` prop disables Submit correctly? Both `input` and `textarea` variants present?
4. **`EditorOverlay`** — `autoCorrect="off"`, `autoCapitalize="off"`, `spellCheck={false}` all on the textarea?
5. **`Toast.tsx`** — `role="alert"` for error level, `role="status"` for others? `×` button has `aria-label="Dismiss"`?
6. **Queue ordering** — `notify` and `open_url` auto-advance the queue (they call `pop()` synchronously via microtask). Confirm the queue does NOT get stuck waiting for user input on these fire-and-forget methods.
7. **Touch targets** — verify button heights will be ≥ 44px via CSS. Add a note comment if CSS is missing from this phase's scope.

- [ ] **Step 2: Fix any issues found**

Make minimal corrections. For each fix, note what was wrong in the commit message.

- [ ] **Step 3: Run full unit suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -15
```

Expected: all pass.

- [ ] **Step 4: Run E2E suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e 2>&1 | tail -15
```

Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/ui/ConfirmDialog.tsx src/ui/SelectSheet.tsx src/ui/InputSheet.tsx src/ui/EditorOverlay.tsx src/ui/Toast.tsx src/ui/ExtensionUIHost.tsx
git commit -m "fix(phase-9): UX review — accessibility, keyboard handlers, queue ordering"
```

---

## Task 9: Journey-Level E2E Tests

**Files:**
- Create: `tests/e2e/extension-ui-host-journey.spec.ts`

These tests simulate realistic multi-step extension interactions: extension registers → invokes UI method → user responds → extension proceeds. They exercise the full round-trip including Pi RPC `extension_ui_response` routing.

- [ ] **Step 1: Create `tests/e2e/extension-ui-host-journey.spec.ts`**

```typescript
/**
 * Journey-level E2E tests for ExtensionUIHost — multi-step extension UI flows.
 *
 * These tests simulate realistic extension lifecycles using __pidroidTest seam
 * helpers and assert that:
 * 1. The UI renders the correct component for each method.
 * 2. User interaction resolves the promise with the correct value.
 * 3. The extension_ui_response is sent back over Pi RPC.
 * 4. Queued requests are served in order.
 * 5. Non-blocking methods (notify, open_url) don't block subsequent requests.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// ── Journey 1: confirm → user allows → extension proceeds ───────────────────

test("journey: extension shows confirm, user taps Allow, extension receives confirmed:true", async ({
  page,
}) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Extension emits a confirm request.
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-confirm-1", "confirm", {
      title: "Delete all files?",
      message: "This cannot be undone.",
      confirmLabel: "Delete",
      cancelLabel: "Cancel",
    });
  });

  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  await expect(dialog).toContainText("Delete all files?");
  await expect(dialog).toContainText("This cannot be undone.");

  await dialog.getByRole("button", { name: "Delete" }).click();

  await expect(dialog).not.toBeVisible({ timeout: 3_000 });

  const response = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("journey-confirm-1"),
  );
  expect(response).toEqual({ ok: true, value: { confirmed: true } });
});

// ── Journey 2: select → user picks → extension receives index ───────────────

test("journey: extension shows select sheet, user picks option, extension receives index", async ({
  page,
}) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-select-1", "select", {
      title: "Choose a provider",
      options: ["Anthropic", "OpenAI", "Mistral"],
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "Choose a provider" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await sheet.getByRole("option", { name: "OpenAI" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const response = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("journey-select-1"),
  );
  expect(response).toEqual({ ok: true, value: { index: 1, label: "OpenAI" } });
});

// ── Journey 3: notify is non-blocking — confirm queued after it is served ───

test("journey: notify does not block a subsequent confirm request", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Fire notify first, then confirm — confirm must appear without waiting for notify to dismiss.
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-notify-nb", "notify", {
      message: "Background task complete",
      durationMs: 10_000,
    });
    window.__pidroidTest!.fireExtensionUIRequest("journey-confirm-nb", "confirm", {
      message: "Proceed with next step?",
    });
  });

  // The confirm dialog must appear (not blocked by the long-lived toast).
  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  await expect(dialog).toContainText("Proceed with next step?");

  // The toast is also visible (non-blocking).
  const toast = page.locator('[role="status"]').filter({ hasText: "Background task complete" });
  await expect(toast).toBeVisible({ timeout: 1_000 });

  await dialog.getByRole("button", { name: "OK" }).click();
  await expect(dialog).not.toBeVisible({ timeout: 3_000 });

  const confirmResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("journey-confirm-nb"),
  );
  expect(confirmResponse).toEqual({ ok: true, value: { confirmed: true } });
});

// ── Journey 4: queue ordering — three requests served FIFO ──────────────────

test("journey: three queued confirms are served in FIFO order", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Fire three confirms in rapid succession.
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("q1", "confirm", { message: "Step 1?" });
    window.__pidroidTest!.fireExtensionUIRequest("q2", "confirm", { message: "Step 2?" });
    window.__pidroidTest!.fireExtensionUIRequest("q3", "confirm", { message: "Step 3?" });
  });

  // Serve them in order.
  for (const [id, msg, answer] of [
    ["q1", "Step 1?", "OK"],
    ["q2", "Step 2?", "Cancel"],
    ["q3", "Step 3?", "OK"],
  ] as const) {
    const dialog = page.locator('[role="alertdialog"]');
    await expect(dialog).toBeVisible({ timeout: 3_000 });
    await expect(dialog).toContainText(msg);
    await dialog.getByRole("button", { name: answer }).click();
    await expect(dialog).not.toBeVisible({ timeout: 3_000 });
    const resp = await page.evaluate(
      (reqId) => window.__pidroidTest!.getLastExtensionUIResponse(reqId),
      id,
    );
    if (answer === "OK") {
      expect((resp as any)?.value?.confirmed).toBe(true);
    } else {
      expect((resp as any)?.value?.confirmed).toBe(false);
    }
  }
});

// ── Journey 5: editor full cycle ─────────────────────────────────────────────

test("journey: extension opens editor, user edits and saves, extension receives new text", async ({
  page,
}) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-editor-1", "editor", {
      title: "Editing AGENTS.md",
      initialText: "# AGENTS\n\nInitial content.",
    });
  });

  const overlay = page.locator('[role="dialog"][aria-label="Editor"]');
  await expect(overlay).toBeVisible({ timeout: 3_000 });

  const textarea = overlay.locator("textarea");
  await textarea.fill("# AGENTS\n\nEdited by user.");
  await overlay.getByRole("button", { name: "Save" }).click();
  await expect(overlay).not.toBeVisible({ timeout: 3_000 });

  const response = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("journey-editor-1"),
  );
  expect(response).toEqual({ ok: true, value: { text: "# AGENTS\n\nEdited by user." } });
});
```

- [ ] **Step 2: Run journey tests**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e -- --grep "journey:" 2>&1 | tail -25
```

Expected: 5 tests pass.

- [ ] **Step 3: Run full E2E suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e 2>&1 | tail -15
```

Expected: all pass.

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/extension-ui-host-journey.spec.ts
git commit -m "test(phase-9): journey-level E2E tests for ExtensionUIHost multi-step flows"
```

---

## Task 10: Final Verification

- [ ] **Step 1: Run the full unit suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -20
```

Expected: zero failures. Note the final pass count.

- [ ] **Step 2: Run the full E2E suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run test:e2e 2>&1 | tail -20
```

Expected: zero failures.

- [ ] **Step 3: Run `tsc --noEmit` (type-check)**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run build 2>&1 | tail -20
```

Expected: zero errors.

- [ ] **Step 4: Verify `ExtensionUIMethod` union is exhaustive — no `default` case falls through**

Check that the `switch (head.method)` in `src/ui/ExtensionUIHost.tsx` handles all 15 members of `ExtensionUIMethod` explicitly. The `default` case should still exist as a guard but should never be reached by any method in the union.

```bash
cd /home/gary/mydata/code/personal/pidroid && grep -n "case \"" src/ui/ExtensionUIHost.tsx | wc -l
```

Expected: 15 (one case per `ExtensionUIMethod` member).

- [ ] **Step 5: Verify the TODO comment in `src/pi-rpc/types.ts:252` is removed**

The Phase-4 TODO comment listing unimplemented methods is now obsolete. Remove it:

In `src/pi-rpc/types.ts`, the old comment block:

```typescript
  // Phase 4 will add: "select" | "confirm" | "input" | "editor" | "notify"
  //                   | "setStatus" | "setWidget" | "setTitle" | "setEditorText"
  //                   | "setEditorComponent" | "setWorkingMessage" | "setFooter"
  //                   | "open_url"
```

should already be gone (replaced by the full union in Task 2 Step 1). Confirm:

```bash
grep -n "Phase 4 will add" /home/gary/mydata/code/personal/pidroid/src/pi-rpc/types.ts
```

Expected: no output (the comment was removed).

- [ ] **Step 6: Commit final state**

```bash
git add src/pi-rpc/types.ts
git commit -m "chore(phase-9): final verification pass — remove stale TODO comment, confirm exhaustive dispatch"
```

---

## Phase 9 summary

| Task | Methods | Pre-Phase-8? | Test layers |
|------|---------|--------------|-------------|
| 1 | UX design doc | Yes | — |
| 2 | `confirm` | Yes | Unit + Playwright |
| 3 | `select` | Yes | Unit + Playwright |
| 4 | `input`, `notify`, `open_url` | Yes | Unit + Playwright |
| 5 | `editor` | Yes | Unit + Playwright |
| 6 | `setTitle`, `setWorkingMessage`, `setStatus`, `setFooter` | Yes (stubs) | Unit |
| 7 | `setWidget`, `setEditorText`, `setEditorComponent` | Yes (stubs) | Unit |
| 8 | UX review | After Tasks 2–7 | — |
| 9 | Journey E2E tests | After Tasks 2–5 | Playwright |
| 10 | Final verification | After all | All |

Tasks 2–5 ship before Phase 8 with full UI and test coverage. Tasks 6–7 ship stubs now and are completed visually when Phase 8 components land (`Header`, `Footer`, `WidgetSlot`, `WorkingIndicator`, `Editor` render prop).
