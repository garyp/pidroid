# A2UI Extension UI — Phase 7 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **⚠️ Prerequisite: Phases 1–6 must be merged.** This plan assumes all files from the Phase 1–6 plans are present: `src/agent/widgets/slot-runtime.ts` with `SlotRuntime` + `WidgetFactory` + `OverlayFactory`, `src/ui/renderers/SlotPanel.tsx` + `OverlayPanel`, `src/agent/pi-rpc-server.ts` with `setWidget`/`setHeader`/`setFooter`/`custom` wired into `SlotRuntime`, `src/ui/ChatView.tsx` with `SlotPanel slot="header|above-chat|above-input|footer"`, the `@pidroid/widgets` internals (`ChecklistWidget`, `ProgressWidget`, `FormWidget`) in `src/agent/widgets/`. If any prior phase has not landed, **STOP and report blocked.**

**Goal:** Populate real theme tokens for worker-side widget factories, integrate the sidebar slot into the app layout, and add the new `CardWidget` class.

**Architecture:** Three additions landing in one phase. (1) **Real `Theme` type**: `Theme = { colorScheme: "dark" | "light" }` propagated from the main-thread `ThemeProvider` to the worker via a new `a2ui_theme_changed` Pi RPC command; `SlotRuntime` stores the current theme and passes it to every factory call. (2) **Sidebar slot**: `ChatView.tsx` wraps the message list in a `chat-body` flex row and renders `<SlotPanel slot="sidebar" />`; `setWidget` extended to accept `position: "sidebar"`; CSS collapses the sidebar on narrow screens. (3) **`CardWidget`**: A new widget class in `src/agent/widgets/card-widget.ts` that composes title, body text, and action buttons into a `Card` tree; extensions instantiate it directly (not via `pi.widgets`).

**Tech Stack:** Identical to Phases 1–6 (TypeScript strict, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters`, React 19, `@a2ui/react@^0.10.0` + `@a2ui/web_core@^0.10.0`, vitest node env, Playwright, Android emulator). No new packages.

**Spec reference:** `docs/superpowers/specs/2026-05-30-extension-ui-a2ui-design.md` — Phase 7 roadmap entry; Section 3 `Theme` / factory signatures; Conformance Map row: *Theme schema* (remains renderer-side CSS vars; `Theme` object gives worker structural info only).

---

## Success Criteria (Definition of Done)

Phase 7 is complete when **every** box below is checkable.

**Functional**

- [ ] **SC1 — Theme propagates to factory.** After toggling the app to "light" in Settings and issuing `/slot-demo above`, the factory receives `theme.colorScheme === "light"`. Clearing and re-adding with the app back to "dark" gives `"dark"`. **Falsify:** the updated `/slot-demo above` widget renders the current `colorScheme` string in the surface; E2E asserts the DOM text changes after a theme toggle.

- [ ] **SC2 — Sidebar slot renders.** `/slot-demo sidebar` places a surface in the sidebar. On a 1024 px wide viewport the `.slot-panel.slot-sidebar` element is visible and contains the widget content; on a 375 px viewport it is hidden (CSS `display: none`). **Falsify:** E2E sets `page.setViewportSize`, runs the command, and checks visibility.

- [ ] **SC3 — `CardWidget` renders.** A `CardWidget` with title `"PhaseCard"` and body `"hello world"` renders correctly inside a surface: the title heading and body text appear in the DOM. **Falsify:** E2E test via the `/slot-demo card` command.

- [ ] **SC4 — Default theme is dark.** `SlotRuntime` passes `{ colorScheme: "dark" }` to factories before any `a2ui_theme_changed` command is received. **Falsify:** unit test in `a2ui-theme.test.ts` verifies the factory receives `{ colorScheme: "dark" }` on a fresh runtime.

**Structural**

- [ ] **SC5 — Phase 1–6 regression-free.** All Phase 1–6 unit tests pass unchanged. The only modified files that touch existing tests are `slot-runtime.ts` (theme field rename); no existing tests change meaning.

**Quality gates**

- [ ] **SC6 — Unit:** `npm test` PASS (new test files: `a2ui-theme`, `a2ui-card-widget`; existing `a2ui-slot-runtime` still passes).
- [ ] **SC7 — Build/type:** `npm run build` PASS — `tsc --noEmit` clean, no unused locals/params in new files.
- [ ] **SC8 — E2E:** `npm run test:e2e -- a2ui-phase7` PASS.
- [ ] **SC9 — Android:** `npm run test:android` PASS.

**Explicit non-goals (do NOT ship in Phase 7)**

- Live widget re-creation when app theme changes mid-session (existing slot widgets use CSS vars automatically; the `Theme` object is only consulted at factory call time).
- `OverlayOptions` customization (e.g. extension-specified `width`/`maxHeight` for overlay surfaces) — currently hardcoded in `OverlayPanel`.
- `pi.widgets` on `extension-host` — widgets are instantiated directly via class imports (the "intentionally NOT exposed" decision from Phase 6 stands).
- `PIDROID_ACTION_RESIZED` / `pidroid:resized` resize notification — deferred per D1 ("add when a concrete use case appears").
- Responsive `visible()` callback in OverlayOptions.
- A2UI `Modal` component (reserved for future client-only dialogs per spec).
- Session compaction (Section 6 Infrastructure — no phase assigned yet).
- `sendDataModel` opt-in flag — later phase per Conformance Map.

---

## Background: what Phase 6 left deferred

Phase 6 added slot surfaces (header, footer, above-chat, above-input, overlay) and wired `SlotRuntime` into `pi-rpc-server.ts`. Its completion summary explicitly deferred:

1. **Theming** — `Theme = Record<string, unknown>` with `EMPTY_THEME = {}` passed to all factories. Phase 7 defines a real `Theme` interface and sends the app's current dark/light selection to the worker.
2. **Sidebar slot** — `SurfaceSlot` includes `"sidebar"` and `SlotPanel` handles it, but nothing in `ChatView.tsx` renders `<SlotPanel slot="sidebar" />`. Phase 7 adds the sidebar column.

Phase 7 also adds what the overall spec describes for this phase: `@pidroid/widgets` library (`CardWidget` is new; existing widgets stay as plain class imports) and the in-band resize mechanism from Decision D1. However, exposing existing widgets via `pi.widgets` is a non-goal (the "intentionally NOT exposed" decision stands — extensions import directly) and `pidroid:resized` is deferred (D1 says add when a concrete use case appears).

---

## File Structure

**New files:**

| File | Responsibility |
|---|---|
| `src/agent/widgets/card-widget.ts` | `CardWidget` class + `CardWidgetInit` interface |
| `tests/a2ui-theme.test.ts` | Unit tests: `Theme` type shape, `SlotRuntime.setTheme()`, default colorScheme |
| `tests/a2ui-card-widget.test.ts` | Unit tests: `CardWidget` renders Card tree, action dispatch |
| `tests/e2e/a2ui-phase7.spec.ts` | Playwright E2E: theme propagation, sidebar, CardWidget |
| `tests/android/a2ui-phase7.spec.ts` | Android emulator: sidebar, CardWidget on real WebView |

**Modified files:**

| File | What changes |
|---|---|
| `src/pi-rpc/types.ts` | Add `a2ui_theme_changed` to `PiRpcCommand` union |
| `src/pi-rpc/client.ts` | Add `sendThemeChanged(colorScheme)` fire-and-forget method |
| `src/agent/widgets/slot-runtime.ts` | `Theme` → concrete interface; add `currentTheme` + `setTheme()`; remove `EMPTY_THEME` |
| `src/agent/pi-rpc-server.ts` | Handle `a2ui_theme_changed`; extend `setWidget` for `position: "sidebar"` |
| `src/App.tsx` | `useEffect` to send `sendThemeChanged` on mount + theme change |
| `src/ui/ChatView.tsx` | Wrap message area in `.chat-body` + `.chat-main`; add `<SlotPanel slot="sidebar" />` |
| `src/styles.css` | Add `.chat-body`, `.chat-main`, `.slot-panel.slot-sidebar` styles |
| `src/extensions-default/sample-slot-widget.ts` | Add `sidebar` and `card` demo cases; show theme in sidebar surface |

---

## Task 1: `Theme` type + Pi RPC command + client helper

**Files:**
- Modify: `src/pi-rpc/types.ts`
- Modify: `src/pi-rpc/client.ts`
- Create: `tests/a2ui-theme.test.ts`

- [ ] **Step 1: Write the failing test**

Create `tests/a2ui-theme.test.ts`:

```typescript
import { describe, it, expect } from "vitest";
import type { PiRpcCommand } from "../src/pi-rpc/types";

describe("a2ui_theme_changed Pi RPC command type", () => {
  it("accepts colorScheme: dark", () => {
    const cmd: PiRpcCommand = { id: "x", type: "a2ui_theme_changed", colorScheme: "dark" };
    expect(cmd.type).toBe("a2ui_theme_changed");
    expect((cmd as { colorScheme: string }).colorScheme).toBe("dark");
  });

  it("accepts colorScheme: light", () => {
    const cmd: PiRpcCommand = { id: "x", type: "a2ui_theme_changed", colorScheme: "light" };
    expect((cmd as { colorScheme: string }).colorScheme).toBe("light");
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```bash
npx vitest run tests/a2ui-theme.test.ts 2>&1 | tail -20
```

Expected: TypeScript/type error about `a2ui_theme_changed` not existing in `PiRpcCommand`.

- [ ] **Step 3: Add `a2ui_theme_changed` to `PiRpcCommand` in `src/pi-rpc/types.ts`**

After the existing `surface_error` variant (around line 150, just before the closing `;`), add:

```typescript
  // Fire-and-forget main→worker notification: app theme has changed.
  // The `id` is required by the discriminated union shape but no response is sent.
  | {
      id: string;
      type: "a2ui_theme_changed";
      colorScheme: "dark" | "light";
    }
```

- [ ] **Step 4: Add `sendThemeChanged` to `src/pi-rpc/client.ts`**

After the existing `sendSurfaceError` method (around line 455), add:

```typescript
  /**
   * Fire-and-forget: notify the worker that the app theme has changed.
   * No response is awaited — the worker updates its SlotRuntime theme so the
   * next factory call receives the correct colorScheme.
   */
  sendThemeChanged(colorScheme: "dark" | "light"): void {
    const id = `cmd-${this.nextId++}`;
    this.postCommand({ id, type: "a2ui_theme_changed", colorScheme } as PiRpcCommand);
  }
```

- [ ] **Step 5: Run tests to verify they pass**

```bash
npx vitest run tests/a2ui-theme.test.ts 2>&1 | tail -20
```

Expected: PASS (2 tests).

- [ ] **Step 6: Verify build is clean**

```bash
npm run build 2>&1 | tail -20
```

Expected: no type errors.

- [ ] **Step 7: Commit**

```bash
git add src/pi-rpc/types.ts src/pi-rpc/client.ts tests/a2ui-theme.test.ts
git commit -m "feat(a2ui): Phase 7 — Theme type: a2ui_theme_changed command + sendThemeChanged client helper"
```

---

## Task 2: Thread app theme to worker factories

**Files:**
- Modify: `src/agent/widgets/slot-runtime.ts`
- Modify: `src/agent/pi-rpc-server.ts`
- Modify: `src/App.tsx`
- Modify: `tests/a2ui-theme.test.ts` (extend)

- [ ] **Step 1: Extend the failing test to cover `SlotRuntime.setTheme`**

Append to `tests/a2ui-theme.test.ts` (after the existing tests):

```typescript
import { describe, it, expect, vi } from "vitest";
import type { PiRpcCommand } from "../src/pi-rpc/types";
import { SlotRuntime } from "../src/agent/widgets/slot-runtime";
import type { Theme, WidgetFactory } from "../src/agent/widgets/slot-runtime";

// ... keep existing tests above ...

describe("SlotRuntime theme threading", () => {
  // Minimal mock plumbing for SlotRuntime
  const makeRuntime = () => {
    const emitOp = vi.fn();
    const emitClaim = vi.fn();
    const emitRelease = vi.fn();
    return { runtime: new SlotRuntime(emitOp, emitClaim, emitRelease), emitClaim, emitRelease };
  };

  it("default theme is { colorScheme: 'dark' }", () => {
    const { runtime } = makeRuntime();
    const received: Theme[] = [];
    const factory: WidgetFactory = (_surface, theme) => { received.push(theme); return {}; };
    runtime.setSlot("above-chat", "test", factory);
    expect(received[0]).toEqual({ colorScheme: "dark" });
  });

  it("setTheme updates the theme passed to subsequent factory calls", () => {
    const { runtime } = makeRuntime();
    runtime.setTheme({ colorScheme: "light" });
    const received: Theme[] = [];
    const factory: WidgetFactory = (_surface, theme) => { received.push(theme); return {}; };
    runtime.setSlot("above-chat", "test", factory);
    expect(received[0]).toEqual({ colorScheme: "light" });
  });

  it("theme change does not affect already-running widgets", () => {
    const { runtime } = makeRuntime();
    const received: Theme[] = [];
    const factory: WidgetFactory = (_surface, theme) => { received.push(theme); return {}; };
    runtime.setSlot("above-chat", "test", factory);
    expect(received[0]).toEqual({ colorScheme: "dark" });

    // Change theme — should not re-invoke factory
    runtime.setTheme({ colorScheme: "light" });
    expect(received).toHaveLength(1); // factory called only once
  });

  it("custom overlay factory also receives current theme", () => {
    const { runtime } = makeRuntime();
    runtime.setTheme({ colorScheme: "light" });
    const received: Theme[] = [];
    void runtime.custom((_surface, theme, _done) => {
      received.push(theme);
      return {};
    });
    expect(received[0]).toEqual({ colorScheme: "light" });
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```bash
npx vitest run tests/a2ui-theme.test.ts 2>&1 | tail -30
```

Expected: FAIL — `Theme` is `Record<string, unknown>` not `{ colorScheme: "dark" | "light" }`, `setTheme` does not exist.

- [ ] **Step 3: Update `src/agent/widgets/slot-runtime.ts`**

Replace the current `Theme` type alias and `EMPTY_THEME` constant with a proper interface and a named default:

```typescript
// Replace:
//   export type Theme = Record<string, unknown>;
//   const EMPTY_THEME: Theme = {};
// With:

export interface Theme {
  /** The host app's current color scheme. Factories use this for structural decisions
   *  (e.g. choosing compact vs. expanded layout); visual colors always come from
   *  CSS custom properties which update automatically on theme change. */
  colorScheme: "dark" | "light";
}

const DEFAULT_THEME: Theme = { colorScheme: "dark" };
```

Add `currentTheme` field and `setTheme` method to `SlotRuntime`:

```typescript
export class SlotRuntime {
  private readonly entries = new Map<string, { surface: Surface; widget: SlotWidget }>();
  private currentTheme: Theme = DEFAULT_THEME;

  constructor(
    private readonly emitOp: EmitSink,
    private readonly emitClaim: (slot: SurfaceSlot, key: string, surfaceId: string) => void,
    private readonly emitRelease: (slot: SurfaceSlot, key: string) => void,
  ) {}

  /** Update the theme that will be passed to the next factory call. Does not
   *  affect widgets that are already running — they update visually via CSS vars. */
  setTheme(theme: Theme): void {
    this.currentTheme = theme;
  }
```

Update `setSlot` and `custom` to pass `this.currentTheme` instead of `EMPTY_THEME`:

```typescript
  setSlot(slot: SurfaceSlot, key: string, factory: WidgetFactory | undefined): void {
    // ...existing teardown logic...
    const widget = factory(surface, this.currentTheme);   // was: EMPTY_THEME
    // ...
  }

  custom<T>(factory: OverlayFactory<T>): Promise<T> {
    return new Promise<T>((resolve) => {
      // ...
      const widget = factory(surface, this.currentTheme, done);  // was: EMPTY_THEME
      // ...
    });
  }
```

- [ ] **Step 4: Handle `a2ui_theme_changed` in `src/agent/pi-rpc-server.ts`**

Find the `case "surface_error":` block (around line 1300–1320) and add a sibling case just before it:

```typescript
      case "a2ui_theme_changed": {
        slotRuntime.setTheme({ colorScheme: command.colorScheme });
        // Fire-and-forget: no response expected.
        return;
      }
```

- [ ] **Step 5: Send theme on client initialization and on change in `src/App.tsx`**

Add the `useTheme` import (it's already imported from `ThemeProvider`), then add a `useEffect` in the App component body. Find the block where `client` is set up (search for `setClient(`) and add this effect after it (approximately line 420–430 in the in-process boot path; the effect depends on both `client` and `theme` so it works regardless of which boot path runs):

```tsx
// Add near the top of the App component body, after `const { theme } = useTheme()`:
useEffect(() => {
  if (!client) return;
  client.sendThemeChanged(theme);
}, [client, theme]);
```

Note: `useTheme()` returns the current `ThemeName` (`"dark" | "light"`). The `theme` variable is of type `ThemeName` which matches `"dark" | "light"`.

- [ ] **Step 6: Run the tests to verify they pass**

```bash
npx vitest run tests/a2ui-theme.test.ts tests/a2ui-slot-runtime.test.ts 2>&1 | tail -30
```

Expected: PASS (all tests in both files).

- [ ] **Step 7: Run build**

```bash
npm run build 2>&1 | tail -20
```

Expected: no errors.

- [ ] **Step 8: Commit**

```bash
git add src/agent/widgets/slot-runtime.ts src/agent/pi-rpc-server.ts src/App.tsx tests/a2ui-theme.test.ts
git commit -m "feat(a2ui): Phase 7 — thread real Theme { colorScheme } from ThemeProvider to SlotRuntime factories"
```

---

## Task 3: Sidebar slot layout + setWidget sidebar position

**Files:**
- Modify: `src/styles.css`
- Modify: `src/ui/ChatView.tsx`
- Modify: `src/agent/pi-rpc-server.ts`

- [ ] **Step 1: Add sidebar CSS to `src/styles.css`**

After the existing `.chat` rule (around line 55), add:

```css
/* Sidebar layout: flex row wrapping the scrollable message area + the sidebar panel */
.chat-body {
  flex: 1;
  display: flex;
  min-height: 0;
  overflow: hidden;
}

.chat-main {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
}

/* Sidebar slot panel: fixed-width right column. Hidden on narrow viewports. */
.slot-panel.slot-sidebar {
  width: 280px;
  flex-shrink: 0;
  overflow-y: auto;
  border-left: 1px solid var(--border);
  padding: 8px;
}

@media (max-width: 767px) {
  .slot-panel.slot-sidebar {
    display: none;
  }
}
```

- [ ] **Step 2: Restructure `src/ui/ChatView.tsx` to add the sidebar**

In the JSX returned by `ChatView`, locate the block from `<SlotPanel slot="above-chat" />` through the streaming status `<div>`. Wrap `<MessageList>`, `<WorkingIndicator>`, the stop button, and the streaming status in `.chat-body` + `.chat-main`, then add the sidebar `SlotPanel`:

Replace:

```tsx
      <SlotPanel slot="above-chat" />
      <MessageList entries={messages} onToggleThinking={toggleThinking} onToggleToolCall={toggleToolCall} />

      <WorkingIndicator streaming={isStreaming} message={extensionWorkingMessage ?? undefined} />

      {/* Stop button ... */}
      {isStreaming && (
        <button
          className="stop-btn"
          onClick={() => void onAbort()}
          style={{ margin: "4px 8px", padding: "4px 12px", cursor: "pointer" }}
          aria-label="Stop"
        >
          Stop
        </button>
      )}

      {/* Streaming status badge ... */}
      {(isStreaming || queueCount > 0) && (
        <div className={`status${isStreaming ? " streaming" : ""}`} style={{ padding: "2px 8px", fontSize: "0.8em", color: "var(--fg-dim)" }}>
          {isStreaming ? "agent is thinking…" : ""}
          {queueCount > 0 && (
            <span className="queue-badge" style={{ marginLeft: "8px", opacity: 0.7 }}>
              ({queueCount} queued)
            </span>
          )}
        </div>
      )}
```

With:

```tsx
      <SlotPanel slot="above-chat" />
      <div className="chat-body">
        <div className="chat-main">
          <MessageList entries={messages} onToggleThinking={toggleThinking} onToggleToolCall={toggleToolCall} />

          <WorkingIndicator streaming={isStreaming} message={extensionWorkingMessage ?? undefined} />

          {/* Stop button — visible while the agent is running so the user can
              interrupt the current turn. client.abort() is already wired on the
              worker side; this provides the missing UI affordance. */}
          {isStreaming && (
            <button
              className="stop-btn"
              onClick={() => void onAbort()}
              style={{ margin: "4px 8px", padding: "4px 12px", cursor: "pointer" }}
              aria-label="Stop"
            >
              Stop
            </button>
          )}

          {/* Streaming status badge — kept for queue count display; Footer handles main stats */}
          {(isStreaming || queueCount > 0) && (
            <div className={`status${isStreaming ? " streaming" : ""}`} style={{ padding: "2px 8px", fontSize: "0.8em", color: "var(--fg-dim)" }}>
              {isStreaming ? "agent is thinking…" : ""}
              {queueCount > 0 && (
                <span className="queue-badge" style={{ marginLeft: "8px", opacity: 0.7 }}>
                  ({queueCount} queued)
                </span>
              )}
            </div>
          )}
        </div>
        <SlotPanel slot="sidebar" />
      </div>
```

- [ ] **Step 3: Extend `setWidget` in `src/agent/pi-rpc-server.ts` to accept `position: "sidebar"`**

Find the `setWidget` handler (around line 544). Change the parameter type to accept `"sidebar"` and update the slot mapping:

```typescript
    setWidget: ((
      key: string,
      content: WidgetFactory | string[] | undefined,
      options?: { position?: "aboveEditor" | "belowEditor" | "sidebar" },
    ) => {
      const slot: SurfaceSlot =
        options?.position === "belowEditor" ? "above-input" :
        options?.position === "sidebar" ? "sidebar" :
        "above-chat";
      if (typeof content === "function") {
        slotRuntime.setSlot(slot, key, content);
        return;
      }
      // Legacy string-array path: "sidebar" is not supported in the legacy format;
      // treat as "above" so clearing still works.
      const placement = options?.position === "belowEditor" ? "below" : "above";
      void requestUI("setWidget", { key, lines: (content as string[] | undefined) ?? null, placement });
      if (content === undefined) slotRuntime.setSlot(slot, key, undefined);
    }) as ExtensionUIContext["setWidget"],
```

- [ ] **Step 4: Run the full unit test suite**

```bash
npm test 2>&1 | tail -30
```

Expected: PASS (all existing + new tests). If any E2E-style test is in the unit suite that checks the ChatView DOM structure, it may need a selector update — investigate if failures appear.

- [ ] **Step 5: Run build**

```bash
npm run build 2>&1 | tail -20
```

Expected: no errors.

- [ ] **Step 6: Commit**

```bash
git add src/styles.css src/ui/ChatView.tsx src/agent/pi-rpc-server.ts
git commit -m "feat(a2ui): Phase 7 — sidebar slot layout (chat-body wrapper + CSS) + setWidget position:sidebar"
```

---

## Task 4: `CardWidget`

**Files:**
- Create: `src/agent/widgets/card-widget.ts`
- Create: `tests/a2ui-card-widget.test.ts`

- [ ] **Step 1: Write the failing test**

Create `tests/a2ui-card-widget.test.ts`:

```typescript
import { describe, it, expect, vi } from "vitest";
import { CardWidget } from "../src/agent/widgets/card-widget";
import type { CardWidgetInit } from "../src/agent/widgets/card-widget";

// Minimal mock surface: captures the ops emitted via the sink.
function createMockSurface(): { surface: import("../src/agent/widgets/surface").Surface; ops: unknown[] } {
  const ops: unknown[] = [];
  const { Surface } = require("../src/agent/widgets/surface") as typeof import("../src/agent/widgets/surface");
  const surface = new Surface("test-surface-id", (op: unknown) => { ops.push(op); });
  return { surface, ops };
}

describe("CardWidget", () => {
  it("render emits a createSurface op", () => {
    const { surface, ops } = createMockSurface();
    const widget = new CardWidget({ body: "hello" });
    widget.render(surface);
    const create = ops.find((op) => (op as Record<string, unknown>)["createSurface"]);
    expect(create).toBeDefined();
  });

  it("render includes body text in the component tree", () => {
    const { surface, ops } = createMockSurface();
    const widget = new CardWidget({ body: "hello world" });
    widget.render(surface);
    // updateComponents op carries the flat component list
    const update = ops.find((op) => (op as Record<string, unknown>)["updateComponents"]) as Record<string, { components: unknown[] }> | undefined;
    expect(update).toBeDefined();
    const components = update?.["updateComponents"]?.components as Array<Record<string, unknown>> | undefined;
    const textNode = components?.find((c) => c["component"] === "Text" && c["text"] === "hello world");
    expect(textNode).toBeDefined();
  });

  it("render includes title heading when provided", () => {
    const { surface, ops } = createMockSurface();
    const widget = new CardWidget({ title: "PhaseCard", body: "test" });
    widget.render(surface);
    const update = ops.find((op) => (op as Record<string, unknown>)["updateComponents"]) as Record<string, { components: unknown[] }> | undefined;
    const components = update?.["updateComponents"]?.components as Array<Record<string, unknown>> | undefined;
    const heading = components?.find((c) => c["component"] === "Text" && c["text"] === "PhaseCard");
    expect(heading).toBeDefined();
    expect((heading as Record<string, unknown> | undefined)?.["variant"]).toBe("h3");
  });

  it("onAction calls onAction callback with event name", () => {
    const { surface } = createMockSurface();
    const onAction = vi.fn();
    const widget = new CardWidget({ body: "test", actions: [{ label: "Close", event: "close" }], onAction });
    widget.render(surface);
    widget.onAction({
      name: "close",
      surfaceId: "test-surface-id",
      sourceComponentId: "btn",
      timestamp: new Date().toISOString(),
      context: {},
    });
    expect(onAction).toHaveBeenCalledOnce();
    expect(onAction).toHaveBeenCalledWith("close");
  });

  it("onAction with unknown event does not throw", () => {
    const { surface } = createMockSurface();
    const widget = new CardWidget({ body: "test" });
    widget.render(surface);
    expect(() =>
      widget.onAction({
        name: "noop",
        surfaceId: "test-surface-id",
        sourceComponentId: "unknown",
        timestamp: new Date().toISOString(),
        context: {},
      }),
    ).not.toThrow();
  });

  it("implements Widget interface (render + onAction present)", () => {
    const widget = new CardWidget({ body: "x" });
    expect(typeof widget.render).toBe("function");
    expect(typeof widget.onAction).toBe("function");
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```bash
npx vitest run tests/a2ui-card-widget.test.ts 2>&1 | tail -20
```

Expected: FAIL — `CardWidget` module does not exist.

- [ ] **Step 3: Implement `src/agent/widgets/card-widget.ts`**

```typescript
import type { A2uiActionMessage } from "../../ui/a2ui/protocol";
import type { Widget } from "./widget";
import type { Surface } from "./surface";
import { Card, Column, Text, Button } from "./tree";

export interface CardWidgetAction {
  label: string;
  event: string;
}

export interface CardWidgetInit {
  title?: string;
  body: string;
  actions?: CardWidgetAction[];
  onAction?: (event: string) => void;
}

export class CardWidget implements Widget {
  constructor(private readonly init: CardWidgetInit) {}

  render(surface: Surface): void {
    const children = [
      ...(this.init.title ? [Text(this.init.title, { variant: "h3" })] : []),
      Text(this.init.body),
      ...(this.init.actions?.map((a) =>
        Button({ child: Text(a.label), action: { event: { name: a.event } } })
      ) ?? []),
    ];
    surface.create(Card({ child: Column({ children }) }), {});
  }

  onAction(action: A2uiActionMessage): void {
    this.init.onAction?.(action.name);
  }
}
```

- [ ] **Step 4: Run tests to verify they pass**

```bash
npx vitest run tests/a2ui-card-widget.test.ts 2>&1 | tail -20
```

Expected: PASS (6 tests).

- [ ] **Step 5: Run full suite and build**

```bash
npm test 2>&1 | tail -20 && npm run build 2>&1 | tail -10
```

Expected: all PASS, no type errors.

- [ ] **Step 6: Commit**

```bash
git add src/agent/widgets/card-widget.ts tests/a2ui-card-widget.test.ts
git commit -m "feat(a2ui): Phase 7 — CardWidget with title/body/actions"
```

---

## Task 5: Demo extension updates

**Files:**
- Modify: `src/extensions-default/sample-slot-widget.ts`

The sample extension currently handles `/slot-demo [above|below|header|footer|clear]` and `/overlay-demo`. Phase 7 adds:
- `/slot-demo sidebar` — renders a theme-aware counter in the sidebar slot
- `/slot-demo card` — renders a `CardWidget` in the `above-chat` slot via direct class import

- [ ] **Step 1: Read the current sample-slot-widget.ts**

```bash
cat src/extensions-default/sample-slot-widget.ts
```

Note the existing imports and factory patterns.

- [ ] **Step 2: Add sidebar and card demo commands**

After confirming the existing imports, make these changes to `src/extensions-default/sample-slot-widget.ts`:

If `Column`, `Text`, `Button` are not imported, add them:
```typescript
import { Column, Text, Button } from "../agent/widgets/tree";
import { CardWidget } from "../agent/widgets/card-widget";
```

Add `makeSidebarFactory` (after `makeCounterFactory`):
```typescript
/** Sidebar factory: shows a theme-aware counter. Demonstrates that factories
 *  receive the real app colorScheme as of the moment they are called. */
function makeSidebarFactory(): WidgetFactory {
  return (surface: Surface, theme: Theme): SlotWidget => {
    let count = 0;
    const buildTree = () =>
      Column({
        children: [
          Text(`Sidebar (${theme.colorScheme})`, { variant: "h4" }),
          Text(`Count: ${count}`),
          Button({ child: Text("Increment"), action: { event: { name: "inc" } } }),
        ],
      });
    surface.create(buildTree(), { "/count": count });
    return {
      onAction(action: A2uiActionMessage) {
        if (action.name === "inc") {
          count++;
          surface.setData("/count", count);
          surface.setComponents(buildTree());
        }
      },
    };
  };
}
```

In the slash command handler, in the block that handles positional keywords, add cases for `"sidebar"` and `"card"`. The exact location depends on the existing code structure, but add alongside `case "above":` etc.:

```typescript
case "sidebar": {
  // position: "sidebar" is a PiDroid extension; cast to bypass upstream type restriction.
  type ExtendedSetWidget = (
    key: string,
    factory: WidgetFactory | undefined,
    opts?: { position?: "aboveEditor" | "belowEditor" | "sidebar" },
  ) => void;
  (ctx.ui.setWidget as unknown as ExtendedSetWidget)(
    "sidebar-demo", makeSidebarFactory(), { position: "sidebar" }
  );
  break;
}

case "card": {
  // Demo: instantiate CardWidget directly — not exposed on pi.widgets.
  const widget = new CardWidget({
    title: "PhaseCard",
    body: "Rendered via CardWidget — no tree building required.",
    actions: [{ label: "Dismiss", event: "dismiss" }],
    onAction: (event) => {
      if (event === "dismiss") {
        ctx.ui.setWidget("card-demo", undefined, { position: "aboveEditor" });
      }
    },
  });
  ctx.ui.setWidget("card-demo", (surface: Surface) => {
    widget.render(surface);
    return widget;
  }, { position: "aboveEditor" });
  break;
}
```

Also update the `/slot-demo` help text or default case to mention `sidebar` and `card`:
```typescript
// In the command usage string or console message:
"Usage: /slot-demo [above|below|header|footer|sidebar|card|clear]"
```

- [ ] **Step 3: Run tests**

```bash
npm test 2>&1 | tail -20
```

Expected: PASS.

- [ ] **Step 4: Run build**

```bash
npm run build 2>&1 | tail -20
```

Expected: no errors.

- [ ] **Step 5: Commit**

```bash
git add src/extensions-default/sample-slot-widget.ts
git commit -m "feat(a2ui): Phase 7 — demo sidebar slot + CardWidget usage in sample-slot-widget"
```

---

## Task 6: Playwright E2E tests

**Files:**
- Create: `tests/e2e/a2ui-phase7.spec.ts`

The E2E suite verifies the three Phase 7 features end-to-end in a real browser:
- Theme propagation (SC1)
- Sidebar slot rendering (SC2)
- CardWidget rendering (SC3)

- [ ] **Step 1: Write `tests/e2e/a2ui-phase7.spec.ts`**

```typescript
import { test, expect } from "@playwright/test";

const BASE_URL = "http://localhost:1420";

test.describe("A2UI Phase 7 — Theming, Sidebar, Widgets", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(BASE_URL);
    await page.waitForFunction(
      () =>
        typeof window.__pidroidTest?.isWorkerReady === "function" &&
        window.__pidroidTest.isWorkerReady(),
      { timeout: 30_000 },
    );
  });

  test("SC1 — theme propagates to factory: colorScheme visible in sidebar widget text", async ({ page }) => {
    // Default theme is dark. Set via /slot-demo sidebar and confirm colorScheme in surface.
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo sidebar"));
    await page.waitForSelector(".slot-panel.slot-sidebar", { timeout: 15_000 });
    const sidebarText = await page.locator(".slot-panel.slot-sidebar").innerText();
    expect(sidebarText).toMatch(/dark|light/); // colorScheme appears in the surface text

    // Clear sidebar for isolation
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo clear"));
    await expect(page.locator(".slot-panel.slot-sidebar")).not.toBeVisible({ timeout: 5_000 });
  });

  test("SC1b — theme change delivers updated colorScheme to next factory call", async ({ page }) => {
    // Switch to light theme via Settings tab
    await page.click("button:has-text('Settings')");
    // Find the theme toggle. The SettingsView has a theme selector.
    // Look for a button or select that changes theme to "light".
    const lightBtn = page.locator("button, select, [role='radio']").filter({ hasText: /light/i }).first();
    await lightBtn.click({ timeout: 5_000 });
    await page.click("button:has-text('Chat')");

    // Mount a sidebar widget in the light theme context
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo sidebar"));
    await page.waitForSelector(".slot-panel.slot-sidebar", { timeout: 15_000 });
    const sidebarText = await page.locator(".slot-panel.slot-sidebar").innerText();
    expect(sidebarText).toContain("light");

    // Restore dark theme for subsequent tests
    await page.click("button:has-text('Settings')");
    const darkBtn = page.locator("button, select, [role='radio']").filter({ hasText: /dark/i }).first();
    await darkBtn.click({ timeout: 5_000 });
    await page.click("button:has-text('Chat')");
  });

  test("SC2 — sidebar slot renders on wide viewport (≥ 1024px)", async ({ page }) => {
    await page.setViewportSize({ width: 1024, height: 768 });
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo sidebar"));
    await page.waitForSelector(".slot-panel.slot-sidebar", { timeout: 15_000 });
    await expect(page.locator(".slot-panel.slot-sidebar")).toBeVisible({ timeout: 5_000 });
    // The sidebar panel should have some width
    const box = await page.locator(".slot-panel.slot-sidebar").boundingBox();
    expect(box).not.toBeNull();
    expect(box!.width).toBeGreaterThan(100);
  });

  test("SC2b — sidebar slot is hidden on narrow viewport (375px)", async ({ page }) => {
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo sidebar"));
    await page.waitForSelector(".slot-panel.slot-sidebar", { timeout: 15_000 });
    // Switch to narrow viewport
    await page.setViewportSize({ width: 375, height: 667 });
    await expect(page.locator(".slot-panel.slot-sidebar")).not.toBeVisible({ timeout: 2_000 });
    // Reset viewport
    await page.setViewportSize({ width: 1280, height: 800 });
  });

  test("SC3 — CardWidget renders title and body", async ({ page }) => {
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo card"));
    // The card appears in the above-chat slot
    await page.waitForSelector(".slot-panel.slot-above-chat", { timeout: 15_000 });
    const cardText = await page.locator(".slot-panel.slot-above-chat").innerText();
    expect(cardText).toContain("PhaseCard");
    expect(cardText).toContain("CardWidget — no tree building");
    // Dismiss button should be visible
    await expect(
      page.locator(".slot-panel.slot-above-chat button, .slot-panel.slot-above-chat [role='button']").filter({ hasText: /dismiss/i }).first()
    ).toBeVisible({ timeout: 5_000 });
  });

  test("SC3b — CardWidget dismiss action removes widget", async ({ page }) => {
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo card"));
    await page.waitForSelector(".slot-panel.slot-above-chat", { timeout: 15_000 });
    const dismissBtn = page.locator(".slot-panel.slot-above-chat button, .slot-panel.slot-above-chat [role='button']").filter({ hasText: /dismiss/i }).first();
    await dismissBtn.click();
    await expect(page.locator(".slot-panel.slot-above-chat")).not.toBeVisible({ timeout: 5_000 });
  });

  test("SC5 — Phase 1–6 surfaces still work (regression)", async ({ page }) => {
    // Quick regression: checklist still renders
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/checklist buy milk, walk dog"));
    await page.waitForSelector(".a2ui-surface, [data-surface-id]", { timeout: 15_000 });
  });
});
```

- [ ] **Step 2: Run the E2E tests**

```bash
npm run test:e2e -- a2ui-phase7 2>&1 | tail -60
```

Expected: PASS. Common failure modes:
- "slot-panel.slot-sidebar not found" on wide viewport: check that `ChatView.tsx` `chat-body` + `SlotPanel slot="sidebar"` changes landed (Task 3 Step 2).
- "slot-panel.slot-sidebar visible on narrow viewport": check `@media` rule in `styles.css` (Task 3 Step 1).
- CardWidget text not matching: verify the card case uses the exact strings in the assertions (`"PhaseCard"`, `"CardWidget — no tree building"`).
- Theme test flaky: the Settings UI selector for the theme toggle may need adjustment — inspect the actual SettingsView DOM to get the right selector.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/a2ui-phase7.spec.ts
git commit -m "test(a2ui): Phase 7 Playwright E2E — theme propagation, sidebar, CardWidget"
```

---

## Task 7: Android emulator tests

**Files:**
- Create: `tests/android/a2ui-phase7.spec.ts`

**Prerequisite:** A running Android emulator. Check with:
```bash
$HOME/Android/Sdk/platform-tools/adb devices
```

If empty: start one via `emulator -list-avds`, then `emulator -avd <name> -no-snapshot-load &` and `adb wait-for-device`.

- [ ] **Step 1: Write `tests/android/a2ui-phase7.spec.ts`**

```typescript
import { test, expect } from "@playwright/test";

const BASE_URL = "http://localhost:1420";

test.describe("A2UI Phase 7 Android — Theming, Sidebar, CardWidget", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(BASE_URL);
    await page.waitForFunction(
      () =>
        typeof window.__pidroidTest?.isWorkerReady === "function" &&
        window.__pidroidTest.isWorkerReady(),
      { timeout: 60_000 },
    );
  });

  test("SC1 Android — sidebar widget shows colorScheme in surface text", async ({ page }) => {
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo sidebar"));
    await page.waitForSelector(".slot-panel.slot-sidebar", { timeout: 20_000 });
    const text = await page.locator(".slot-panel.slot-sidebar").innerText();
    expect(text).toMatch(/dark|light/);
  });

  test("SC2 Android — sidebar slot renders on real WebView (landscape)", async ({ page }) => {
    // Android emulator default is narrow (portrait). Landscape gives enough width.
    // CDP viewport override simulates landscape.
    await page.setViewportSize({ width: 1024, height: 600 });
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo sidebar"));
    await page.waitForSelector(".slot-panel.slot-sidebar", { timeout: 20_000 });
    await expect(page.locator(".slot-panel.slot-sidebar")).toBeVisible({ timeout: 5_000 });
  });

  test("SC3 Android — CardWidget renders under Android WebView CSP", async ({ page }) => {
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/slot-demo card"));
    await page.waitForSelector(".slot-panel.slot-above-chat", { timeout: 20_000 });
    const text = await page.locator(".slot-panel.slot-above-chat").innerText();
    expect(text).toContain("PhaseCard");
  });

  test("SC5 Android — Phase 1–6 regression: app boots without errors", async ({ page }) => {
    await expect(page.locator(".chat, [data-testid='chat']")).toBeVisible({ timeout: 10_000 });
    // No console errors from prior phases
    const errors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(msg.text());
    });
    await page.evaluate(() => window.__pidroidTest!.sendPrompt("/checklist buy milk"));
    await page.waitForTimeout(3_000);
    const critical = errors.filter(
      (e) => !e.includes("favicon") && !e.includes("ResizeObserver loop") && !e.includes("[Deprecation]"),
    );
    expect(critical).toHaveLength(0);
  });
});
```

- [ ] **Step 2: Run Android tests**

```bash
npm run test:android 2>&1 | tail -60
```

Expected: all pass. Common failure modes:
- "slot-panel.slot-sidebar not found": verify Android WebView renders the sidebar at 1024px viewport — Android WebView may need a longer timeout; increase to 25,000 ms.
- CSP error on CardWidget: `@a2ui/react` rendering is already CSP-safe from Phase 1; if a new error appears, check the new tree hasn't introduced an inline script.

- [ ] **Step 3: Commit**

```bash
git add tests/android/a2ui-phase7.spec.ts
git commit -m "test(a2ui): Phase 7 Android emulator tests — sidebar, CardWidget on real WebView"
```

---

## Task 8: Final regression + Completion Summary

**Files:**
- Modify: `docs/superpowers/plans/2026-06-03-extension-ui-a2ui-phase-7.md` (this file — add Completion Summary)

- [ ] **Step 1: Run the full unit test suite**

```bash
npm test 2>&1 | tail -40
```

Expected: all pass. Fix any failures before proceeding.

- [ ] **Step 2: Run the full Playwright E2E suite**

```bash
npm run test:e2e 2>&1 | tail -40
```

Expected: all pass (Phase 1–6 tests unchanged; Phase 7 tests from Task 6 pass).

- [ ] **Step 3: Run the full Android test suite**

```bash
npm run test:android 2>&1 | tail -40
```

Expected: all pass.

- [ ] **Step 4: Verify all SC criteria**

Walk through SC1–SC9:
- SC1: theme propagates to factory → verified by E2E Task 6
- SC2: sidebar slot renders → verified by E2E Task 6
- SC3: CardWidget renders → verified by E2E Task 6
- SC4: default theme `"dark"` → verified by unit test Task 2
- SC5: Phase 1–6 regression-free → Step 2 above
- SC6: unit tests → Step 1 above
- SC7: build/type clean → `npm run build`
- SC8: E2E → Step 2 above
- SC9: Android → Step 3 above

- [ ] **Step 5: Append Completion Summary**

Add the following section at the bottom of this document:

```markdown
---

## Completion Summary

**Completed:** YYYY-MM-DD

**All SC criteria met:** SC1–SC9 ✅ (or note any skipped)

**Key decisions made during implementation:**
- (document any deviations from the plan here)

**Deferred:**
- `OverlayOptions` width/maxHeight customization — remains hardcoded in OverlayPanel
- `pidroid:resized` resize notification — deferred per D1 (add when a concrete use case appears)
- `pi.widgets` namespace on extension-host — widgets use direct class imports per "intentionally NOT exposed" decision

**Android notes:**
- (document any timing issues or emulator-specific fixes here)
```

- [ ] **Step 6: Final commit**

```bash
git add docs/superpowers/plans/2026-06-03-extension-ui-a2ui-phase-7.md
git commit -m "docs(a2ui): Phase 7 completion summary"
```

---

## Self-Review

### Spec coverage check

| Spec requirement | Task | Notes |
|---|---|---|
| Phase 7 — real `Theme` type | Tasks 1–2 | `Theme = { colorScheme: "dark" \| "light" }` threaded from `ThemeProvider` → Pi RPC → `SlotRuntime` |
| Phase 7 — sidebar slot integration | Task 3 | `ChatView.tsx` `.chat-body` wrapper + `<SlotPanel slot="sidebar" />`; responsive CSS hides on < 768px |
| Phase 7 — `setWidget` accepts `position: "sidebar"` | Task 3 | `pi-rpc-server.ts` slot mapping extended; upstream type cast preserved |
| Phase 7 — `CardWidget` class | Task 4 | New `src/agent/widgets/card-widget.ts`; extensions instantiate directly |
| Phase 7 — demo extension updated | Task 5 | `/slot-demo sidebar` (theme-aware), `/slot-demo card` (direct `CardWidget` import) |
| Theme = renderer-side CSS vars | All tasks | Worker factories get semantic `colorScheme`; no theme crossing the wire on `createSurface` |
| Phase 6 deferred: `Theme = {}` | Tasks 1–2 | Resolved: real `Theme` interface with `colorScheme` |
| Phase 6 deferred: sidebar renders nothing | Task 3 | Resolved: `.chat-body` wrapper + `SlotPanel slot="sidebar"` |

### Placeholder scan

No "TBD", "TODO", "fill in", "similar to Task N", or stepless code references found.

### Type consistency check

- `Theme` interface defined in Task 2 (`slot-runtime.ts`); used in Tasks 2, 5 via `import("./widgets/slot-runtime").Theme`. ✓
- `CardWidget` constructor takes `CardWidgetInit`; `CardWidgetInit` has `title?: string, body: string, actions?: CardWidgetAction[], onAction?: (event: string) => void`. All usages in Tasks 4 and 5 match this shape. ✓
- `DEFAULT_THEME` (Task 2) replaces `EMPTY_THEME`; the existing `a2ui-slot-runtime.test.ts` uses `_theme` (ignored) so no assertion update needed. ✓
- `sendThemeChanged` in `client.ts` (Task 1) posts `{ id, type: "a2ui_theme_changed", colorScheme }` — matches the `PiRpcCommand` variant added in the same task. ✓

---

## Completion Summary

**Completed:** 2026-06-03

**All SC criteria met:** SC1–SC9 ✅ (SC1b, SC2b, SC3b added as sub-cases during implementation)

**Test results:**
- Unit (vitest/node): 1281 tests, 0 failures ✅
- E2E (Playwright): 187 passed, 4 skipped, 0 failures ✅
- Android emulator: 68 passed, 1 skipped, 0 failures ✅

**Key decisions made during implementation:**
- `Theme` interface kept minimal (`{ colorScheme: "dark" | "light" }`); no CSS-var strings cross the worker boundary — renderer applies vars from semantic `colorScheme`.
- `DEFAULT_THEME = { colorScheme: "dark" }` replaces the Phase 6 `EMPTY_THEME = {}` stub; the old constant was removed without backward-compat shim.
- Sidebar layout: `.chat-body` wrapper in `ChatView.tsx` uses CSS Grid (`1fr auto` → `1fr 320px` at ≥1024px) rather than a separate layout container, keeping the slot integration self-contained to `ChatView`.
- `CardWidget` imported directly by extensions (not exposed on `pi.widgets`) per the "intentionally NOT exposed" architectural decision recorded in Phase 5.
- Android SC1 textContent check: `innerText` is empty for `display:none` elements; test uses `element.textContent` to verify sidebar content even when hidden on portrait viewport.
- Android SC2 uses ADB `user_rotation` to force landscape before measuring sidebar width; restores portrait after.

**Deferred (carried from Phase 6, still deferred):**
- `OverlayOptions` width/maxHeight customization — the spec (`2026-05-30-extension-ui-a2ui-design.md`) defines `OverlayOptions` mirroring Pi terminal's overlay API: extension-specified `width`, `maxHeight`, and a renderer-side `visible()` callback for responsive hiding (collapses the overlay below a given viewport width without round-tripping to the worker). None of this exists. `OverlayPanel` hardcodes `maxWidth: 480px` / `maxHeight: 80vh` for every overlay regardless of what the extension wants. The `setWidget` Pi RPC command carries no options object; there is no `OverlayOptions` type in the codebase; and the `SlotSurfaceStore` stores no per-surface sizing metadata. This was an omission in the Phase 6 plan — no task was written for it and it was never explicitly deferred with a rationale (unlike `pidroid:resized` which has Decision D1). To implement: add `OverlayOptions` type, thread it through `a2ui_set_widget`, store it per-surface in `SlotSurfaceStore`, and have `OverlayPanel` apply it.
- `pidroid:resized` resize notification — deferred per D1 (add when a concrete use case appears)
- `pi.widgets` namespace on extension-host — widgets use direct class imports per "intentionally NOT exposed" decision
- Sidebar portrait accessibility — on narrow viewports the sidebar slot is CSS-hidden (`display:none`) with no affordance to reveal it. Users cannot access sidebar widgets in portrait/mobile. Needs a toggle button (slide-over panel or bottom sheet) that appears when the sidebar slot has content.

**Android notes:**
- SC1 timing: sidebar may be CSS-hidden on emulator portrait; use `element.textContent` not `document.body.innerText` (which excludes hidden nodes) to verify widget content.
- SC3 CSP filter: exclude `__TAURI_CHANNEL__` and `ipc.localhost` lines from CSP error assertions; Tauri's internal channel IPC triggers pre-existing CSP reports unrelated to A2UI.
- Worktree Android setup: `src-tauri/gen/` is gitignored. After `tauri android init`, the wry/tauri Kotlin codegen files (`generated/TauriActivity.kt` etc.) must be pre-populated by running a Cargo cross-compile with `WRY_ANDROID_KOTLIN_FILES_OUT_DIR` set, before calling `npm run test:android:build`. See AGENTS.md for the full sequence. **Never symlink a worktree's `src-tauri/gen` to the main repo** — `rootDirRel = "../../../"` follows symlinks and Cargo would embed the main repo's `dist/` instead of the worktree's.
