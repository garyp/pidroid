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

---

## Token additions needed

The following CSS custom properties are referenced in this document but are **not** present in `src/ui/theme.css` (38-token Phase 8 set). They must be added to `theme.css` before Task 4 (`notify`) is implemented. Do not add them in Task 1 (this task is content-only).

| Token | Suggested value | Purpose |
|---|---|---|
| `--error-bg` | `#2a1a1a` | Toast background for `notify` with `level: "error"` |
| `--error-fg` | `#e06c75` | Toast text for `notify` with `level: "error"` (matches existing `--error`) |

**Cross-reference:** `--banner-bg` and `--banner-fg` (used by default `notify` level) are already present in the Phase 8 token set. Only the error-level variant tokens are missing.
