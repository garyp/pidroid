# Copy Message Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a user copy any user or assistant message's source text to the system clipboard from PiDroid's transcript, via a low-emphasis copy affordance revealed on hover/focus (pointer) or long-press (touch).

**Architecture:** A pure-JS clipboard hook (`useCopyToClipboard`) with an async-Clipboard-API → legacy-`execCommand` fallback; a small `CopyButton` presenting its status; a `useLongPress` pointer primitive; and a `MessageActions` wrapper that both `UserMessage` and `AssistantMessage` render, revealing the button via CSS (hover/focus) or long-press state (touch). No native Tauri clipboard command is added in v1 — the Android task validates the JS path and only escalates to a Rust command if the WebView gates both JS paths.

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`), React 19, Vitest + jsdom + `@testing-library/react` (`renderHook`, `render`, `fireEvent`), Playwright (real stack + Tauri IPC mock), Android emulator vitest suite (CDP via `evaluateInTarget`).

**Spec:** `docs/superpowers/specs/2026-07-20-copy-message.md`

## Global Constraints

- **TS strict / `verbatimModuleSyntax` / `noUnusedLocals` / `noUnusedParameters`** — use `import type` for type-only symbols; no unused imports/params.
- **Copy the message's SOURCE text, not rendered HTML.** Both renderers already receive the raw `text` prop — no wire/prop change is needed.
- **No new Pi RPC commands and no new worker code.** This is renderer-only (`src/ui/**`). It therefore does NOT trigger the mandatory-Android-for-worker-changes rule — but the spec still requires an on-device clipboard check (Task 7) because WebView clipboard permission is the primary platform risk.
- **Whole-message copy only in v1.** Per-code-block copy buttons are out of scope; leave a documented extension point.
- **Terminal aesthetic:** the affordance stays unobtrusive (opacity 0 until revealed); the transcript stays dense.
- **Branch:** develop on `claude/pi-upgrade-followup-q35mtf`; commit directly after each task's tests pass.
- **Test commands:** `npx vitest run tests/<file>` (single), `npm test` (full unit), `npm run build` (typecheck: `tsc --noEmit`), `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-<n>/chrome-linux/chrome npx playwright test tests/e2e/<file>` (Playwright in sandbox), `npm run test:android` / targeted android spec.

---

## Task 1: `useCopyToClipboard` hook

The clipboard write with graceful fallback + a transient status the UI can render.

**Files:**
- Create: `src/ui/useCopyToClipboard.ts`
- Test: `tests/use-copy-to-clipboard.test.tsx`

**Interfaces:**
- Produces:
  - `type CopyStatus = "idle" | "copied" | "error"`
  - `function useCopyToClipboard(resetMs?: number): { status: CopyStatus; copy: (text: string) => Promise<void> }`

- [ ] **Step 1: Write the failing test**

Create `tests/use-copy-to-clipboard.test.tsx`:

```tsx
// @vitest-environment jsdom
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";
import { useCopyToClipboard } from "../src/ui/useCopyToClipboard";

describe("useCopyToClipboard", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("writes via navigator.clipboard.writeText and toggles status to 'copied'", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const { result } = renderHook(() => useCopyToClipboard());
    expect(result.current.status).toBe("idle");
    await act(async () => {
      await result.current.copy("hello source");
    });
    expect(writeText).toHaveBeenCalledWith("hello source");
    expect(result.current.status).toBe("copied");
  });

  it("resets 'copied' back to 'idle' after resetMs", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const { result } = renderHook(() => useCopyToClipboard(1500));
    await act(async () => {
      await result.current.copy("x");
    });
    expect(result.current.status).toBe("copied");
    act(() => {
      vi.advanceTimersByTime(1500);
    });
    expect(result.current.status).toBe("idle");
  });

  it("falls back to execCommand when the async Clipboard API rejects", async () => {
    const writeText = vi.fn().mockRejectedValue(new Error("blocked"));
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const execCommand = vi.fn().mockReturnValue(true);
    // jsdom has no execCommand by default.
    (document as unknown as { execCommand: unknown }).execCommand = execCommand;
    const { result } = renderHook(() => useCopyToClipboard());
    await act(async () => {
      await result.current.copy("fallback text");
    });
    expect(execCommand).toHaveBeenCalledWith("copy");
    expect(result.current.status).toBe("copied");
  });

  it("sets status 'error' when both paths fail", async () => {
    const writeText = vi.fn().mockRejectedValue(new Error("blocked"));
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    (document as unknown as { execCommand: unknown }).execCommand = vi.fn().mockReturnValue(false);
    const { result } = renderHook(() => useCopyToClipboard());
    await act(async () => {
      await result.current.copy("nope");
    });
    await waitFor(() => expect(result.current.status).toBe("error"));
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/use-copy-to-clipboard.test.tsx`
Expected: FAIL (`useCopyToClipboard` module does not exist).

- [ ] **Step 3: Write the implementation**

Create `src/ui/useCopyToClipboard.ts`:

```ts
import { useCallback, useEffect, useRef, useState } from "react";

export type CopyStatus = "idle" | "copied" | "error";

/**
 * Write `text` to the system clipboard, preferring the async Clipboard API and
 * falling back to the legacy execCommand path for WebView contexts where the
 * async API is unavailable or permission-gated. Returns true on success.
 *
 * Contingency (see plan / spec): if a real device shows BOTH paths fail under
 * PiDroid's Android WebView, add a Tauri `copy_to_clipboard` command and route
 * a third fallback through it here. Not implemented in v1 (YAGNI) — validated
 * by the Android task first.
 */
async function writeClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Async API present but rejected (permission/secure-context) — fall through.
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.top = "-9999px";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

/**
 * Clipboard-copy hook exposing a transient status ("copied"/"error" auto-reset
 * to "idle" after `resetMs`). The UI renders the status as a confirmation.
 */
export function useCopyToClipboard(resetMs = 1500): {
  status: CopyStatus;
  copy: (text: string) => Promise<void>;
} {
  const [status, setStatus] = useState<CopyStatus>("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );

  const copy = useCallback(
    async (text: string) => {
      const ok = await writeClipboard(text);
      setStatus(ok ? "copied" : "error");
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => setStatus("idle"), resetMs);
    },
    [resetMs],
  );

  return { status, copy };
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `npx vitest run tests/use-copy-to-clipboard.test.tsx`
Expected: PASS (all 4 cases).

- [ ] **Step 5: Commit**

```bash
git add src/ui/useCopyToClipboard.ts tests/use-copy-to-clipboard.test.tsx
git commit -m "feat(ui): useCopyToClipboard hook with clipboard-API + execCommand fallback"
```

---

## Task 2: `CopyButton` component

A low-emphasis button that copies `text` and renders the hook's status.

**Files:**
- Create: `src/ui/CopyButton.tsx`
- Test: `tests/copy-button.test.tsx`

**Interfaces:**
- Consumes: `useCopyToClipboard` (Task 1).
- Produces: `function CopyButton(props: { text: string; className?: string }): JSX.Element`. Renders a `<button class="copy-button" aria-label="Copy message">` whose label reflects status ("Copy" / "Copied" / "Copy failed").

- [ ] **Step 1: Write the failing test**

Create `tests/copy-button.test.tsx`:

```tsx
// @vitest-environment jsdom
import { describe, it, expect, afterEach, beforeEach, vi } from "vitest";
import { render, screen, cleanup, fireEvent, waitFor } from "@testing-library/react";
import { CopyButton } from "../src/ui/CopyButton";

afterEach(cleanup);
beforeEach(() => vi.restoreAllMocks());

describe("CopyButton", () => {
  it("copies the given source text on click and shows a Copied confirmation", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    render(<CopyButton text="the raw source" />);
    const btn = screen.getByRole("button", { name: /copy message/i });
    fireEvent.click(btn);
    expect(writeText).toHaveBeenCalledWith("the raw source");
    await waitFor(() => expect(btn.textContent).toMatch(/copied/i));
  });

  it("shows a failure label when the copy fails", async () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockRejectedValue(new Error("x")) } });
    (document as unknown as { execCommand: unknown }).execCommand = vi.fn().mockReturnValue(false);
    render(<CopyButton text="x" />);
    const btn = screen.getByRole("button", { name: /copy message/i });
    fireEvent.click(btn);
    await waitFor(() => expect(btn.textContent).toMatch(/failed/i));
  });

  it("does not propagate the click to ancestors (won't toggle a parent card)", () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    const onParentClick = vi.fn();
    render(
      <div onClick={onParentClick}>
        <CopyButton text="y" />
      </div>,
    );
    fireEvent.click(screen.getByRole("button", { name: /copy message/i }));
    expect(onParentClick).not.toHaveBeenCalled();
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/copy-button.test.tsx`
Expected: FAIL (`CopyButton` module does not exist).

- [ ] **Step 3: Write the implementation**

Create `src/ui/CopyButton.tsx`:

```tsx
import type React from "react";
import { useCopyToClipboard } from "./useCopyToClipboard";

const LABEL: Record<string, string> = {
  idle: "Copy",
  copied: "Copied",
  error: "Copy failed",
};

/**
 * Low-emphasis copy affordance. Copies the message SOURCE text (v1: whole
 * message). Extension point: a future per-code-block variant would render one
 * CopyButton per fenced block with that block's raw text instead of the whole
 * message — keep this component text-agnostic so it can be reused there.
 */
export function CopyButton({ text, className }: { text: string; className?: string }) {
  const { status, copy } = useCopyToClipboard();
  const onClick = (e: React.MouseEvent) => {
    // Don't let the copy click bubble into a message card's own click handler
    // (e.g. a collapsible tool/thinking block toggle).
    e.stopPropagation();
    void copy(text);
  };
  return (
    <button
      type="button"
      className={`copy-button${className ? ` ${className}` : ""}`}
      aria-label="Copy message"
      title="Copy message"
      data-copy-status={status}
      onClick={onClick}
    >
      {LABEL[status]}
    </button>
  );
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `npx vitest run tests/copy-button.test.tsx`
Expected: PASS (all 3 cases).

- [ ] **Step 5: Commit**

```bash
git add src/ui/CopyButton.tsx tests/copy-button.test.tsx
git commit -m "feat(ui): CopyButton component surfacing copy status"
```

---

## Task 3: `useLongPress` pointer primitive

Detect a touch/pointer hold (for revealing the copy affordance on mobile) without eating scroll or text-selection gestures.

**Files:**
- Create: `src/ui/useLongPress.ts`
- Test: `tests/use-long-press.test.tsx`

**Interfaces:**
- Produces:
  - `interface LongPressHandlers { onPointerDown; onPointerMove; onPointerUp; onPointerLeave; onPointerCancel }` (all `(e: React.PointerEvent) => void`, except `onPointerUp`/`onPointerLeave`/`onPointerCancel` which take no meaningful arg).
  - `function useLongPress(onLongPress: () => void, holdMs?: number): LongPressHandlers`

- [ ] **Step 1: Write the failing test**

Create `tests/use-long-press.test.tsx`:

```tsx
// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, cleanup, fireEvent } from "@testing-library/react";
import { useLongPress } from "../src/ui/useLongPress";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function Harness({ onLongPress, holdMs }: { onLongPress: () => void; holdMs?: number }) {
  const handlers = useLongPress(onLongPress, holdMs);
  return (
    <div data-testid="target" {...handlers}>
      hold me
    </div>
  );
}

describe("useLongPress", () => {
  it("fires after the hold duration with no movement", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onLongPress={cb} holdMs={450} />);
    const el = getByTestId("target");
    fireEvent.pointerDown(el, { clientX: 10, clientY: 10, button: 0 });
    vi.advanceTimersByTime(449);
    expect(cb).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(cb).toHaveBeenCalledTimes(1);
  });

  it("cancels when the pointer moves beyond tolerance (scroll/drag)", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onLongPress={cb} holdMs={450} />);
    const el = getByTestId("target");
    fireEvent.pointerDown(el, { clientX: 10, clientY: 10, button: 0 });
    fireEvent.pointerMove(el, { clientX: 10, clientY: 60 }); // 50px > tolerance
    vi.advanceTimersByTime(500);
    expect(cb).not.toHaveBeenCalled();
  });

  it("cancels on early pointer up", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onLongPress={cb} holdMs={450} />);
    const el = getByTestId("target");
    fireEvent.pointerDown(el, { clientX: 10, clientY: 10, button: 0 });
    vi.advanceTimersByTime(200);
    fireEvent.pointerUp(el);
    vi.advanceTimersByTime(500);
    expect(cb).not.toHaveBeenCalled();
  });

  it("ignores non-primary buttons (e.g. right-click)", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onLongPress={cb} holdMs={450} />);
    const el = getByTestId("target");
    fireEvent.pointerDown(el, { clientX: 10, clientY: 10, button: 2 });
    vi.advanceTimersByTime(500);
    expect(cb).not.toHaveBeenCalled();
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/use-long-press.test.tsx`
Expected: FAIL (`useLongPress` module does not exist).

- [ ] **Step 3: Write the implementation**

Create `src/ui/useLongPress.ts`:

```ts
import { useCallback, useEffect, useRef } from "react";
import type React from "react";

const DEFAULT_HOLD_MS = 450;
const MOVE_TOLERANCE_PX = 10;

export interface LongPressHandlers {
  onPointerDown: (e: React.PointerEvent) => void;
  onPointerMove: (e: React.PointerEvent) => void;
  onPointerUp: () => void;
  onPointerLeave: () => void;
  onPointerCancel: () => void;
}

/**
 * Fire `onLongPress` after `holdMs` of a stationary primary-pointer hold.
 * Cancels if the pointer moves beyond MOVE_TOLERANCE_PX (a scroll or drag) or
 * is released early, so it never competes with scrolling or text selection.
 */
export function useLongPress(onLongPress: () => void, holdMs = DEFAULT_HOLD_MS): LongPressHandlers {
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const origin = useRef<{ x: number; y: number } | null>(null);

  const clear = useCallback(() => {
    if (timer.current) {
      clearTimeout(timer.current);
      timer.current = undefined;
    }
    origin.current = null;
  }, []);

  useEffect(() => clear, [clear]);

  const onPointerDown = useCallback(
    (e: React.PointerEvent) => {
      if (e.button !== 0) return; // primary button / touch only
      origin.current = { x: e.clientX, y: e.clientY };
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => {
        onLongPress();
        clear();
      }, holdMs);
    },
    [onLongPress, holdMs, clear],
  );

  const onPointerMove = useCallback(
    (e: React.PointerEvent) => {
      if (!origin.current) return;
      const dx = Math.abs(e.clientX - origin.current.x);
      const dy = Math.abs(e.clientY - origin.current.y);
      if (dx > MOVE_TOLERANCE_PX || dy > MOVE_TOLERANCE_PX) clear();
    },
    [clear],
  );

  return { onPointerDown, onPointerMove, onPointerUp: clear, onPointerLeave: clear, onPointerCancel: clear };
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `npx vitest run tests/use-long-press.test.tsx`
Expected: PASS (all 4 cases).

- [ ] **Step 5: Commit**

```bash
git add src/ui/useLongPress.ts tests/use-long-press.test.tsx
git commit -m "feat(ui): useLongPress pointer-hold primitive"
```

---

## Task 4: `MessageActions` wrapper + reveal CSS

A shared wrapper both message renderers use: positions the `CopyButton`, reveals it on hover/focus (CSS) or long-press (state), and hides it again on blur.

**Files:**
- Create: `src/ui/MessageActions.tsx`
- Modify: `src/styles.css` (append reveal rules)
- Test: `tests/message-actions.test.tsx`

**Interfaces:**
- Consumes: `CopyButton` (Task 2), `useLongPress` (Task 3).
- Produces: `function MessageActions(props: { text: string; className?: string; children: React.ReactNode }): JSX.Element`. Renders `<div class="msg-actions-host">` containing `children` and a `<div class="msg-actions">` holding the `CopyButton`. Adds class `revealed` when long-pressed.

- [ ] **Step 1: Write the failing test**

Create `tests/message-actions.test.tsx`:

```tsx
// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, screen, cleanup, fireEvent, act } from "@testing-library/react";
import { MessageActions } from "../src/ui/MessageActions";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("MessageActions", () => {
  it("renders its children and a copy button for the given text", () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    render(
      <MessageActions text="raw">
        <div>child content</div>
      </MessageActions>,
    );
    expect(screen.getByText("child content")).toBeDefined();
    expect(screen.getByRole("button", { name: /copy message/i })).toBeDefined();
  });

  it("adds the 'revealed' class after a long-press", () => {
    vi.useFakeTimers();
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    const { container } = render(
      <MessageActions text="raw">
        <div>c</div>
      </MessageActions>,
    );
    const host = container.querySelector(".msg-actions-host") as HTMLElement;
    expect(host.className).not.toMatch(/revealed/);
    fireEvent.pointerDown(host, { clientX: 5, clientY: 5, button: 0 });
    // The hold timer fires setRevealed(true) — a React state update, so flush
    // the timer inside act() to apply it before asserting.
    act(() => {
      vi.advanceTimersByTime(500);
    });
    expect(host.className).toMatch(/revealed/);
  });

  it("hides again (drops 'revealed') on blur leaving the host", () => {
    vi.useFakeTimers();
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    const { container } = render(
      <MessageActions text="raw">
        <div>c</div>
      </MessageActions>,
    );
    const host = container.querySelector(".msg-actions-host") as HTMLElement;
    fireEvent.pointerDown(host, { clientX: 5, clientY: 5, button: 0 });
    act(() => {
      vi.advanceTimersByTime(500);
    });
    expect(host.className).toMatch(/revealed/);
    // Blur with relatedTarget outside the host clears the revealed state.
    fireEvent.blur(host, { relatedTarget: document.body });
    expect(host.className).not.toMatch(/revealed/);
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/message-actions.test.tsx`
Expected: FAIL (`MessageActions` module does not exist).

- [ ] **Step 3: Write the component**

Create `src/ui/MessageActions.tsx`:

```tsx
import type React from "react";
import { useState } from "react";
import { CopyButton } from "./CopyButton";
import { useLongPress } from "./useLongPress";

/**
 * Wraps a message body and provides a low-emphasis copy affordance. The button
 * is hidden (opacity 0) until revealed:
 *  - pointer/desktop: CSS reveals on :hover / :focus-within (see styles.css)
 *  - touch: a long-press sets `revealed`, adding the `.revealed` class
 * Blur leaving the host hides it again so it doesn't linger after use.
 */
export function MessageActions({
  text,
  className,
  children,
}: {
  text: string;
  className?: string;
  children: React.ReactNode;
}) {
  const [revealed, setRevealed] = useState(false);
  const longPress = useLongPress(() => setRevealed(true));

  return (
    <div
      className={`msg-actions-host${revealed ? " revealed" : ""}${className ? ` ${className}` : ""}`}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setRevealed(false);
      }}
      {...longPress}
    >
      {children}
      <div className="msg-actions">
        <CopyButton text={text} />
      </div>
    </div>
  );
}
```

- [ ] **Step 4: Append the reveal CSS**

Append to `src/styles.css`:

```css
/* Copy affordance on messages (spec: 2026-07-20-copy-message). Hidden until
   revealed on hover/focus (pointer) or long-press (touch, .revealed). */
.msg-actions-host {
  position: relative;
}
.msg-actions {
  position: absolute;
  top: 2px;
  right: 4px;
  opacity: 0;
  pointer-events: none;
  transition: opacity 120ms ease;
}
.msg-actions-host:hover .msg-actions,
.msg-actions-host:focus-within .msg-actions,
.msg-actions-host.revealed .msg-actions {
  opacity: 1;
  pointer-events: auto;
}
.copy-button {
  font-family: monospace;
  font-size: 0.72em;
  line-height: 1;
  padding: 2px 6px;
  color: var(--fg-dim);
  background: var(--bg-elevated);
  border: 1px solid var(--border);
  border-radius: 3px;
  cursor: pointer;
}
.copy-button:hover {
  color: var(--fg);
  border-color: var(--accent-dim);
}
.copy-button[data-copy-status="copied"] {
  color: var(--accent);
  border-color: var(--accent-dim);
}
.copy-button[data-copy-status="error"] {
  color: var(--error);
}
@media (prefers-reduced-motion: reduce) {
  .msg-actions {
    transition: none;
  }
}
```

- [ ] **Step 5: Run the test to verify it passes**

Run: `npx vitest run tests/message-actions.test.tsx`
Expected: PASS (all 3 cases).

- [ ] **Step 6: Commit**

```bash
git add src/ui/MessageActions.tsx src/styles.css tests/message-actions.test.tsx
git commit -m "feat(ui): MessageActions wrapper + hover/long-press reveal CSS"
```

---

## Task 5: Integrate into `UserMessage` and `AssistantMessage`

Wrap both renderers' bodies in `MessageActions`, passing the raw `text` as the copy source.

**Files:**
- Modify: `src/ui/renderers/UserMessage.tsx`
- Modify: `src/ui/renderers/AssistantMessage.tsx`
- Test: `tests/renderers/user-message.test.tsx` (extend), `tests/renderers/assistant-message.test.tsx` (extend)

**Interfaces:**
- Consumes: `MessageActions` (Task 4).
- Produces: no prop changes — both components keep their existing props; the `.msg-user` / `.msg-assistant` inner elements are preserved (existing tests/selectors keep working).

- [ ] **Step 1: Write the failing tests (extend both renderer specs)**

Append to `tests/renderers/user-message.test.tsx` (inside its `describe`, or add one):

```tsx
it("exposes a copy button carrying the raw user text", () => {
  vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
  render(<UserMessage text="raw user source" />);
  const btn = screen.getByRole("button", { name: /copy message/i });
  fireEvent.click(btn);
  expect((navigator.clipboard.writeText as unknown as import("vitest").Mock)).toHaveBeenCalledWith(
    "raw user source",
  );
});
```

Ensure that file imports `fireEvent` and `vi` (add to the existing `@testing-library/react` and `vitest` imports if missing).

Append to `tests/renderers/assistant-message.test.tsx`:

```tsx
it("copies the raw markdown SOURCE, not the rendered HTML", () => {
  vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
  render(<AssistantMessage text={"# Heading\n\n`code`"} complete={true} isError={false} />);
  const btn = screen.getByRole("button", { name: /copy message/i });
  fireEvent.click(btn);
  expect((navigator.clipboard.writeText as unknown as import("vitest").Mock)).toHaveBeenCalledWith(
    "# Heading\n\n`code`",
  );
});
```

Ensure `fireEvent` and `vi` are imported in that file too.

- [ ] **Step 2: Run to verify they fail**

Run: `npx vitest run tests/renderers/user-message.test.tsx tests/renderers/assistant-message.test.tsx`
Expected: FAIL (no copy button in the DOM yet).

- [ ] **Step 3: Wrap `UserMessage`**

Rewrite `src/ui/renderers/UserMessage.tsx`:

```tsx
import { MessageActions } from "../MessageActions";

interface UserMessageProps {
  text: string;
}

export function UserMessage({ text }: UserMessageProps) {
  return (
    <MessageActions text={text}>
      <div
        className="msg-user"
        style={{
          padding: "6px 8px",
          background: "var(--user-bg)",
          color: "var(--user-fg)",
          whiteSpace: "pre-wrap",
          wordBreak: "break-word",
          borderLeft: "2px solid var(--accent-dim)",
          margin: "2px 0",
          fontFamily: "monospace",
          fontSize: "0.95em",
        }}
      >
        {text}
      </div>
    </MessageActions>
  );
}
```

- [ ] **Step 4: Wrap `AssistantMessage`**

Rewrite `src/ui/renderers/AssistantMessage.tsx`'s return (keep the imports + `html` memo unchanged, add the `MessageActions` import):

```tsx
import { useMemo } from "react";
import DOMPurify from "dompurify";
import { renderMarkdown } from "../syntax/markdown";
import { MessageActions } from "../MessageActions";

interface AssistantMessageProps {
  text: string;
  complete: boolean;
  isError?: boolean;
}

export function AssistantMessage({ text, complete, isError }: AssistantMessageProps) {
  const html = useMemo(() => DOMPurify.sanitize(renderMarkdown(text)), [text]);

  return (
    <MessageActions text={text}>
      <div
        className="msg-assistant"
        style={{
          padding: "4px 8px",
          color: isError ? "var(--error)" : "var(--assistant-fg)",
          background: "var(--assistant-bg)",
          fontFamily: "monospace",
          fontSize: "0.9em",
        }}
      >
        {/* eslint-disable-next-line react/no-danger */}
        <div dangerouslySetInnerHTML={{ __html: html }} />
        {!complete && (
          <span className="streaming-cursor" aria-hidden="true">
            ▊
          </span>
        )}
      </div>
    </MessageActions>
  );
}
```

- [ ] **Step 5: Run renderer tests + full unit suite + typecheck**

Run: `npx vitest run tests/renderers/user-message.test.tsx tests/renderers/assistant-message.test.tsx`
Expected: PASS (new + existing cases; `.msg-user`/`.msg-assistant`/`.streaming-cursor` selectors still resolve).

Run: `npm run build`
Expected: 0 errors.

Run: `npm test`
Expected: PASS (whole unit suite).

- [ ] **Step 6: Commit**

```bash
git add src/ui/renderers/UserMessage.tsx src/ui/renderers/AssistantMessage.tsx tests/renderers/user-message.test.tsx tests/renderers/assistant-message.test.tsx
git commit -m "feat(ui): copy affordance on user and assistant messages"
```

---

## Task 6: Playwright E2E — copy on user + assistant messages

**Files:**
- Test: `tests/e2e/copy-message.spec.ts`

**Interfaces:**
- Consumes: the mock-LLM reply (`Hello! You said: <prompt>`), the setup fixture (`test`, `expect`, `waitForWorkerBoot`).

- [ ] **Step 1: Write the E2E spec**

Create `tests/e2e/copy-message.spec.ts`:

```ts
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("copy message", () => {
  test("copies a user and an assistant message's source text to the clipboard", async ({ page }) => {
    // Chromium gates navigator.clipboard behind permissions; grant them so the
    // async Clipboard API path (not the execCommand fallback) is exercised.
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);

    await page.goto("/");
    await waitForWorkerBoot(page);

    const userText = "copy me please";
    await page.getByPlaceholder(/Type a message/).fill(userText);
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(userText, { exact: false })).toBeVisible();
    await expect(page.getByText(/Hello! You said: copy me please/)).toBeVisible({ timeout: 10_000 });

    // --- Copy the user message ---
    const userMsg = page.locator(".msg-actions-host", { has: page.locator(".msg-user") }).first();
    await userMsg.hover(); // reveal the affordance on pointer
    await userMsg.getByRole("button", { name: "Copy message" }).click();
    await expect(userMsg.getByRole("button", { name: "Copy message" })).toHaveText(/Copied/);
    const afterUser = await page.evaluate(() => navigator.clipboard.readText());
    expect(afterUser).toBe(userText);

    // --- Copy the assistant message (raw source == the mock reply text) ---
    const asstMsg = page.locator(".msg-actions-host", { has: page.locator(".msg-assistant") }).first();
    await asstMsg.hover();
    await asstMsg.getByRole("button", { name: "Copy message" }).click();
    await expect(asstMsg.getByRole("button", { name: "Copy message" })).toHaveText(/Copied/);
    const afterAsst = await page.evaluate(() => navigator.clipboard.readText());
    expect(afterAsst).toContain("Hello! You said: copy me please");
  });
});
```

- [ ] **Step 2: Run it**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-<n>/chrome-linux/chrome npx playwright test tests/e2e/copy-message.spec.ts`
(Replace `<n>` with the dir under `/opt/pw-browsers/`; leave the var unset in CI.)
Expected: PASS. If the assistant `.msg-assistant` innerHTML re-renders the reply with markdown, the raw source is still the plain mock string, so `readText()` equals it.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/copy-message.spec.ts
git commit -m "test(e2e): copy user and assistant message text to clipboard"
```

---

## Task 7: Android on-device clipboard verification

The spec's **required** device check: confirm `navigator.clipboard.writeText` actually works under PiDroid's Android WebView (CSP + custom origin). This is where a WebView clipboard-permission gap would surface.

**Files:**
- Test: `tests/android/copy-message.spec.ts`

**Interfaces:**
- Consumes: the android emulator helpers (`listDevices`, `forceStopApp`, `clearAppData`, `startApp`, `forwardWebViewCdp`, `waitFor`, `evaluateInTarget`) from `tests/android/helpers/emulator` — mirror the boot/setup block used by `tests/android/input.spec.ts`.

- [ ] **Step 1: Ensure an emulator is running**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
If empty: `emulator -list-avds` then `emulator -avd <name> -no-snapshot-load &` then `adb wait-for-device`. If genuinely unavailable, REPORT BLOCKED — do not skip.

- [ ] **Step 2: Write the Android spec**

Create `tests/android/copy-message.spec.ts`. Reuse the `beforeAll` boot pattern from `input.spec.ts` (force-stop, clear data, deny `SYSTEM_ALERT_WINDOW`, start app, forward CDP, wait for the tab bar to render). Then drive a prompt and copy through the WebView over CDP:

```ts
import { beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";

let cdpPort = 0;

describe("android copy message", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) throw new Error("No emulator/device attached");
    await forceStopApp();
    await clearAppData();
    await clearLogcat();
    await startApp();
    cdpPort = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 30_000, label: "WebView CDP socket" },
    );
    await waitFor(
      cdpPort,
      async (p) => {
        const json = (await evaluateInTarget(
          p,
          "page",
          "JSON.stringify([...document.querySelectorAll('button.tab')].map(b => b.textContent.trim()))",
        )) as string | undefined;
        return json && json !== "[]" ? JSON.parse(json) : undefined;
      },
      { timeoutMs: 60_000, label: "tab bar render" },
    );
  }, 90_000);

  it("writes an assistant message's text to the Android system clipboard", async () => {
    // Send a prompt via the real editor + Send button through the DOM.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(() => {
        const ta = document.querySelector('.editor textarea');
        const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set;
        setter.call(ta, 'android copy check');
        ta.dispatchEvent(new Event('input', { bubbles: true }));
        [...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Send').click();
        return 'sent';
      })()`,
    );

    // Wait for the mock assistant reply to render.
    await waitFor(
      cdpPort,
      async (p) => {
        const txt = (await evaluateInTarget(
          p,
          "page",
          "document.querySelector('.msg-assistant')?.textContent ?? ''",
        )) as string;
        return txt.includes("Hello! You said: android copy check") ? txt : undefined;
      },
      { timeoutMs: 20_000, label: "assistant reply render" },
    );

    // Click the assistant message's copy button and read the status + clipboard
    // back. readText() from the same WebView origin is the on-device proof the
    // system clipboard actually received the text.
    const result = (await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        const host = [...document.querySelectorAll('.msg-actions-host')]
          .find(h => h.querySelector('.msg-assistant'));
        if (!host) return JSON.stringify({ error: 'no assistant msg-actions-host' });
        host.classList.add('revealed');
        const btn = host.querySelector('.copy-button');
        btn.click();
        // Let the copy promise settle.
        await new Promise(r => setTimeout(r, 300));
        const status = btn.getAttribute('data-copy-status');
        let readBack = null;
        try { readBack = await navigator.clipboard.readText(); } catch (e) { readBack = 'READ_FAILED:' + e; }
        return JSON.stringify({ status, readBack });
      })()`,
    )) as string;
    const parsed = JSON.parse(result) as { error?: string; status?: string; readBack?: string };
    if (parsed.error) throw new Error(parsed.error);
    // Primary assertion: writeText resolved → button shows "copied".
    // If this is "error", the WebView gated BOTH JS clipboard paths — escalate
    // to the Tauri copy_to_clipboard contingency noted in useCopyToClipboard.ts.
    expect(parsed.status, `copy status was '${parsed.status}', readBack=${parsed.readBack}`).toBe("copied");
    // Best-effort: if readText is permitted, it must echo the copied text.
    if (parsed.readBack && !parsed.readBack.startsWith("READ_FAILED")) {
      expect(parsed.readBack).toContain("Hello! You said: android copy check");
    }
  }, 60_000);
});
```

- [ ] **Step 3: Run the targeted Android spec**

Run: `npm run test:android:build && npm run test:android:install && npx vitest run --config vitest.android.config.ts tests/android/copy-message.spec.ts`
Expected: PASS (status `"copied"`). 

If `status` is `"error"`: the WebView blocked both `navigator.clipboard.writeText` and `execCommand("copy")`. Escalate per the contingency: add a Tauri `copy_to_clipboard` command (check `@tauri-apps/plugin-clipboard-manager` first) and a third fallback branch in `writeClipboard`; re-run. Respect the cycle budget, but run at least once.

- [ ] **Step 4: Commit any fixes + the spec**

```bash
git add tests/android/copy-message.spec.ts
git commit -m "test(android): on-device clipboard write for message copy"
```

---

## Task 8: Green gate + push

- [ ] **Step 1: Full unit suite + typecheck**

Run: `npm run build` — Expected: 0 errors.
Run: `npm test` — Expected: PASS.

- [ ] **Step 2: Push the branch**

```bash
git push -u origin claude/pi-upgrade-followup-q35mtf
```

Retry on network failure with exponential backoff (2s, 4s, 8s, 16s).

---

## Self-Review

**Spec coverage:**
- §3 "source text, not HTML" → Task 5 (both renderers pass raw `text`; asserted in the assistant test). ✅
- §3 async Clipboard API + graceful fallback + fail-clear → Task 1 (`writeClipboard` two-path + `"error"` status). ✅
- §3 transient "Copied" confirmation (~1.5s) → Task 1 (`resetMs=1500`) + Task 2 (label). ✅
- §3 long-press (touch) + hover/focus icon (pointer) → Task 3 (`useLongPress`) + Task 4 (reveal CSS + `revealed`). ✅
- §3 whole-message v1 + per-code-block extension point noted → Task 2 comment. ✅
- §3 Android WebView clipboard validation + Tauri fallback contingency → Task 7 (+ contingency doc in Task 1). ✅
- §4 unit / Playwright / Android matrix → Tasks 1–4 (unit), 6 (Playwright), 7 (Android). ✅
- §5 raw-source availability → resolved: both renderers already receive `text` (no wire change), noted in Global Constraints. ✅
- §5 long-press vs scroll/selection conflict → Task 3 (`MOVE_TOLERANCE_PX` cancels on scroll/drag; early-up cancels). ✅

**Placeholder scan:** every code step carries full code; `<n>` in the Playwright/Android chromium path is a real per-sandbox directory lookup (documented in AGENTS.md), not a placeholder. No TBD/TODO-for-later.

**Type consistency:** `CopyStatus`/`useCopyToClipboard` (Task 1) consumed unchanged by `CopyButton` (Task 2); `LongPressHandlers`/`useLongPress` (Task 3) spread into `MessageActions` (Task 4); `MessageActions({ text, className?, children })` consumed by both renderers (Task 5) with no prop changes to `UserMessage`/`AssistantMessage`. `.msg-actions-host` / `.msg-actions` / `.copy-button` / `data-copy-status` names are identical across the component (Tasks 2/4), CSS (Task 4), Playwright (Task 6), and Android (Task 7).
