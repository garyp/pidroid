# Phase 8a: ChatView Foundations — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Establish the ChatView foundation surfaces that Phase 9 and Phase 10 depend on: UX design doc, theme token system, Header, Footer, WorkingIndicator, and WidgetSlot.

**Architecture:** All new components compose inside the existing `ChatView.tsx`. State for extension-controlled slots (`title`, `workingMessage`, `footerLines`, `widgets`) is lifted into `ChatView` as `useState`; components receive the slice they need as props. `ThemeProvider` wraps the React tree in `App.tsx` and exposes CSS custom properties; no component imports colours directly.

**Tech Stack:** React 19, TypeScript strict, Vite, Tailwind CSS (or CSS custom properties — follow the existing style in the codebase), Vitest (unit, node env), Playwright E2E (`tests/e2e/*.spec.ts`).

**Dependencies:** None — this sub-plan is the prerequisite for 8b and 8c.

**Cross-references:**
- Phase 9 Tasks 5–7 consume `setTitle`, `setWorkingMessage`, `setFooter`, `setWidget` prop interfaces defined here.
- Phase 8b's `MessageList` virtualisation slots into the same `ChatView` scaffold built here.
- Phase 8c's `Editor` enhancements replace the existing `Editor.tsx` but reuse the `ChatView` prop interface from Task 8a-5.

---

## File Map

**New files:**
- `docs/ux/phase-8-chatview-design.md` — UX design artifact (Task 1)
- `src/ui/ThemeProvider.tsx` — CSS-var theme provider + token map (Task 2)
- `src/ui/Header.tsx` — session name / model / thinking level header (Task 3)
- `src/ui/Footer.tsx` — three-line status footer (Task 4)
- `src/ui/WorkingIndicator.tsx` — animated spinner + working message (Task 5)
- `src/ui/WidgetSlot.tsx` — above/below-editor extension widget surface (Task 6)
- `src/ui/theme.css` — CSS custom property declarations (Task 2)
- `tests/theme.test.ts` — token presence unit test (Task 2)
- `tests/header.test.ts` — Header unit tests (Task 3)
- `tests/footer.test.ts` — Footer unit tests (Task 4)
- `tests/working-indicator.test.ts` — WorkingIndicator unit tests (Task 5)
- `tests/widget-slot.test.ts` — WidgetSlot unit tests (Task 6)
- `tests/e2e/chatview-foundations.spec.ts` — Playwright journey (Task 7)

**Modified files:**
- `src/ui/ChatView.tsx` — import and compose new components; lift extension-slot state (Tasks 3–6)
- `src/App.tsx` — wrap with `ThemeProvider` (Task 2)
- `src/pi-rpc/types.ts` — add `SessionStats` interface (Task 4)
- `src/pi-rpc/client.ts` — expose `sendGetSessionStats()` helper (Task 4)

---

## Task 1: UX Design Document

**Files:**
- Create: `docs/ux/phase-8-chatview-design.md`

**Goal:** Nail down all visual decisions before any component is written. This doc governs Phase 8a/8b/8c implementors; reference it, don't restate it.

- [ ] **Step 1: Write the UX design document**

Create `docs/ux/phase-8-chatview-design.md`. Required sections (write them in full — no "TBD" placeholders):

**1. Terminal aesthetic constraints**
- Colour tokens: name each ~50 token (see §Theme Tokens below). Dark-theme defaults. Hotswappable.
- Typography: monospace font stack throughout. Assistant text 0.9em, user text 0.95em.
- Touch targets: minimum 44×44 px for any interactive element.
- Density: compact padding (4–8px). No rounded corners > 4px. No drop shadows.

**2. Overall ChatView layout — ASCII wireframe**
```
┌──────────────────────────────────────┐
│ Header (session name · model · level)│  fixed top
├──────────────────────────────────────┤
│                                      │
│  MessageList (virtualised scroll)    │  flex-grow, overflow-y scroll
│                                      │
├──────────────────────────────────────┤
│ WorkingIndicator (spinner + msg)     │  shown when streaming; hidden otherwise
├──────────────────────────────────────┤
│ WidgetSlot[above]                    │  optional; zero-height when empty
├──────────────────────────────────────┤
│ Editor (multi-line textarea + send)  │  fixed bottom area
├──────────────────────────────────────┤
│ WidgetSlot[below]                    │  optional; zero-height when empty
├──────────────────────────────────────┤
│ Footer (3 lines of status)           │  fixed bottom
└──────────────────────────────────────┘
```

**3. Theme tokens (~50 tokens)**
Define a name, dark-theme default, and purpose for each:
- Background group: `--bg`, `--bg-alt`, `--bg-elevated`
- Foreground group: `--fg`, `--fg-dim`, `--fg-muted`
- Border group: `--border`, `--border-focus`
- Accent group: `--accent`, `--accent-dim`
- Status group: `--ok`, `--warn`, `--error`, `--info`
- Thinking-level border colours: `--thinking-off`, `--thinking-low`, `--thinking-medium`, `--thinking-high`, `--thinking-xhigh`
- Context% colours: `--ctx-ok`, `--ctx-warn` (>70%), `--ctx-crit` (>90%)
- Tool status: `--tool-pending`, `--tool-ok`, `--tool-error`
- Code block: `--code-bg`, `--code-fg`
- Banner: `--banner-bg`, `--banner-fg`
- User message: `--user-bg`, `--user-fg`
- Assistant message: `--assistant-bg`, `--assistant-fg`
- Thinking block: `--thinking-bg`, `--thinking-fg`
- Selection / highlight: `--selection-bg`
- Link: `--link`
- Scrollbar: `--scrollbar-thumb`, `--scrollbar-track`

**4. Header design**
- Left: session name (truncated with ellipsis; tap to rename — v2)
- Centre: model short-name + thinking level badge (`[low]`)
- Right: 44×44 area (reserved for action menu — v2)
- Height: 44px. Border-bottom: `var(--border)`. Background: `var(--bg-elevated)`.

**5. Footer design**
- Line 1: `{cwd}  {gitBranch}  {sessionName}` — monospace 0.8em, `var(--fg-dim)`
- Line 2: `{tokens} / {contextPct}%  {cost}  {model}  {thinkingLevel}` — context% coloured per token rules
- Line 3 (optional): extension `setFooter` entries sorted by key; `var(--fg-muted)`
- Background: `var(--bg-elevated)`. Border-top: `var(--border)`.
- Touch targets: each line is selectable text only (no tap action in Phase 8).

**6. WorkingIndicator design**
- Hidden (zero height) when not streaming.
- When visible: 24px height. Left: spinner (CSS animation, 3 dots or single-char rotating). Right: working message text (default: "thinking…"). Monospace 0.8em.
- Extensions override message via `setWorkingMessage`.

**7. WidgetSlot design**
- Renders one or more widget lines from `setWidget(key, lines, placement)`.
- `placement: "above"` → above Editor; `placement: "below"` → below WidgetSlot (below Editor).
- Each widget: key-prefixed line(s) in monospace 0.8em. Border-top: `var(--border)` if non-empty.
- Multiple widgets sorted by key ascending.
- Zero height when no widgets for that placement.

**8. Mobile-specific affordances**
- Swipe gestures: reserved for v2 (do not implement in Phase 8).
- Long-press on messages: reserved for Phase 8b.
- Virtual keyboard: Editor grows with content; viewport meta `height=device-height` prevents layout collapse.
- Scroll-to-bottom: MessageList auto-scrolls on new content; user scroll up disables auto-scroll until they scroll back to bottom.
- Touch highlight: `-webkit-tap-highlight-color: transparent` on buttons and interactive rows.

**9. Open design questions (for implementors to resolve)**
- Should the Header model badge be a tap-target for model cycling? (Design intent: yes, but defer to Phase 8c UX review.)
- Should Footer line 1 truncate session name or cwd first when narrow? (Truncate session name first.)
- WorkingIndicator spinner: CSS-only keyframe rotation or a Unicode spinner (⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏)? (Unicode spinner — no CSS animation dependency.)

- [ ] **Step 2: Commit**

```bash
git add docs/ux/phase-8-chatview-design.md
git commit -m "docs(ux): phase-8 ChatView UX design doc (wireframes, tokens, component specs)"
```

---

## Task 2: Theme Token System

**Files:**
- Create: `src/ui/theme.css`
- Create: `src/ui/ThemeProvider.tsx`
- Create: `tests/theme.test.ts`
- Modify: `src/App.tsx` — wrap with `ThemeProvider`

**Goal:** CSS custom property declarations for the full ~50-token set; `ThemeProvider` applies them via a class on `<html>`.

- [ ] **Step 1: Write the failing test**

Create `tests/theme.test.ts`:
```typescript
import { describe, it, expect } from "vitest";

// Token list mirrors docs/ux/phase-8-chatview-design.md §3.
const REQUIRED_TOKENS = [
  "--bg", "--bg-alt", "--bg-elevated",
  "--fg", "--fg-dim", "--fg-muted",
  "--border", "--border-focus",
  "--accent", "--accent-dim",
  "--ok", "--warn", "--error", "--info",
  "--thinking-off", "--thinking-low", "--thinking-medium", "--thinking-high", "--thinking-xhigh",
  "--ctx-ok", "--ctx-warn", "--ctx-crit",
  "--tool-pending", "--tool-ok", "--tool-error",
  "--code-bg", "--code-fg",
  "--banner-bg", "--banner-fg",
  "--user-bg", "--user-fg",
  "--assistant-bg", "--assistant-fg",
  "--thinking-bg", "--thinking-fg",
  "--selection-bg", "--link",
  "--scrollbar-thumb", "--scrollbar-track",
];

describe("theme.css token coverage", () => {
  it("exports all required tokens", async () => {
    const { readFileSync } = await import("fs");
    const css = readFileSync(new URL("../src/ui/theme.css", import.meta.url), "utf8");
    for (const token of REQUIRED_TOKENS) {
      expect(css, `Missing token ${token}`).toContain(token);
    }
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```
npx vitest run tests/theme.test.ts
```
Expected: FAIL — `src/ui/theme.css` does not exist.

- [ ] **Step 3: Create `src/ui/theme.css`**

Define all tokens under `:root` with dark-theme defaults (match the values from `docs/ux/phase-8-chatview-design.md` §3):

```css
:root {
  --bg: #0d0d0d;
  --bg-alt: #141414;
  --bg-elevated: #1a1a1a;
  --fg: #d4d4d4;
  --fg-dim: #8a8a8a;
  --fg-muted: #555555;
  --border: #2a2a2a;
  --border-focus: #4a4a4a;
  --accent: #4ec9b0;
  --accent-dim: #2a7a6a;
  --ok: #4ec9b0;
  --warn: #e5c07b;
  --error: #e06c75;
  --info: #61afef;
  --thinking-off: #2a2a2a;
  --thinking-low: #2a4a3a;
  --thinking-medium: #3a4a2a;
  --thinking-high: #4a3a2a;
  --thinking-xhigh: #4a2a2a;
  --ctx-ok: #4ec9b0;
  --ctx-warn: #e5c07b;
  --ctx-crit: #e06c75;
  --tool-pending: #61afef;
  --tool-ok: #4ec9b0;
  --tool-error: #e06c75;
  --code-bg: #1a1a2e;
  --code-fg: #abb2bf;
  --banner-bg: #2a2a1a;
  --banner-fg: #e5c07b;
  --user-bg: transparent;
  --user-fg: #d4d4d4;
  --assistant-bg: transparent;
  --assistant-fg: #d4d4d4;
  --thinking-bg: #0d1a1a;
  --thinking-fg: #8a8a8a;
  --selection-bg: #264f78;
  --link: #61afef;
  --scrollbar-thumb: #2a2a2a;
  --scrollbar-track: transparent;
}
```

- [ ] **Step 4: Create `src/ui/ThemeProvider.tsx`**

```typescript
import { type ReactNode } from "react";
import "./theme.css";

export type ThemeName = "dark";

interface ThemeProviderProps {
  theme?: ThemeName;
  children: ReactNode;
}

export function ThemeProvider({ children }: ThemeProviderProps) {
  // Future: swap CSS class on <html> for light/custom themes.
  // For now, dark is the only theme; tokens are declared on :root.
  return <>{children}</>;
}
```

- [ ] **Step 5: Wrap App in `ThemeProvider`**

In `src/App.tsx`, import `ThemeProvider` and wrap the returned JSX tree:
```typescript
import { ThemeProvider } from "./ui/ThemeProvider";
// Wrap root return:
return <ThemeProvider>{/* existing content */}</ThemeProvider>;
```

- [ ] **Step 6: Run test to verify it passes**

```
npx vitest run tests/theme.test.ts
```
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add src/ui/theme.css src/ui/ThemeProvider.tsx src/App.tsx tests/theme.test.ts
git commit -m "feat(theme): CSS token system + ThemeProvider (dark theme, 38 tokens)"
```

---

## Task 3: Header Component

**Files:**
- Create: `src/ui/Header.tsx`
- Create: `tests/header.test.ts`
- Modify: `src/ui/ChatView.tsx` — render `<Header>`; lift `title` / `model` / `thinkingLevel` state

**Goal:** Fixed header bar showing session name, model badge, thinking level. Title overridable by extensions via `setTitle`.

- [ ] **Step 1: Write the failing tests**

Create `tests/header.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { Header } from "../src/ui/Header";

describe("Header", () => {
  it("renders session name", () => {
    render(<Header title="my-session" model="claude-3-7-sonnet" thinkingLevel="low" />);
    expect(screen.getByText("my-session")).toBeDefined();
  });

  it("renders model badge", () => {
    render(<Header title="t" model="claude-3-7-sonnet" thinkingLevel="off" />);
    expect(screen.getByText("claude-3-7-sonnet")).toBeDefined();
  });

  it("renders thinking level badge", () => {
    render(<Header title="t" model="m" thinkingLevel="high" />);
    expect(screen.getByText("[high]")).toBeDefined();
  });

  it("omits thinking badge when level is off", () => {
    render(<Header title="t" model="m" thinkingLevel="off" />);
    expect(screen.queryByText("[off]")).toBeNull();
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```
npx vitest run tests/header.test.ts
```
Expected: FAIL — `Header` not found.

- [ ] **Step 3: Create `src/ui/Header.tsx`**

```typescript
import type { ThinkingLevel } from "../pi-rpc/types";

interface HeaderProps {
  title: string | undefined;
  model: string | undefined;
  thinkingLevel: ThinkingLevel | undefined;
}

export function Header({ title, model, thinkingLevel }: HeaderProps) {
  return (
    <div
      className="chat-header"
      style={{
        display: "flex",
        alignItems: "center",
        gap: "8px",
        padding: "0 8px",
        height: "44px",
        borderBottom: "1px solid var(--border)",
        background: "var(--bg-elevated)",
        fontSize: "0.85em",
        overflow: "hidden",
      }}
    >
      <span style={{ flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
        {title ?? "(untitled)"}
      </span>
      {model && (
        <span style={{ color: "var(--fg-dim)", whiteSpace: "nowrap" }}>{model}</span>
      )}
      {thinkingLevel && thinkingLevel !== "off" && (
        <span style={{ color: "var(--accent-dim)", whiteSpace: "nowrap" }}>[{thinkingLevel}]</span>
      )}
    </div>
  );
}
```

- [ ] **Step 4: Wire `Header` into `ChatView`**

In `src/ui/ChatView.tsx`:
- Add state: `const [title, setTitle] = useState<string | undefined>(undefined);`
- Add state: `const [model, setModel] = useState<string | undefined>(undefined);`
- Add state: `const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevel | undefined>(undefined);`
- Import `Header` and replace the inline `chat-header` div with `<Header title={title ?? sessionName} model={model} thinkingLevel={thinkingLevel} />`.
- In `handleEvent`, handle `thinking_level_changed` → `setThinkingLevel(event.level)`.
- Export a `setTitle` callback prop so `ExtensionUIHost` can call it (Phase 9 Task 6 wires this).

The `ChatView` signature becomes:
```typescript
interface ChatViewProps {
  client: PiRpcClient;
  onSetTitle?: (cb: (title: string | undefined) => void) => void;
}
```
(Phase 9 passes a ref-based callback registrar. For now, `onSetTitle` is optional and unused.)

- [ ] **Step 5: Run tests**

```
npx vitest run tests/header.test.ts
npm test
```
Expected: all PASS.

- [ ] **Step 6: Commit**

```bash
git add src/ui/Header.tsx tests/header.test.ts src/ui/ChatView.tsx
git commit -m "feat(ui): Header component — session title, model badge, thinking level"
```

---

## Task 4: Footer Component

**Files:**
- Create: `src/ui/Footer.tsx`
- Create: `tests/footer.test.ts`
- Modify: `src/pi-rpc/types.ts` — add `SessionStats` interface
- Modify: `src/pi-rpc/client.ts` — add `sendGetSessionStats()` helper
- Modify: `src/ui/ChatView.tsx` — render `<Footer>`; poll session stats

**Goal:** Three-line status footer. Context % colour-coded. Extension `setFooter` entries rendered on line 3.

- [ ] **Step 1: Add `SessionStats` to `types.ts`**

Add after the existing type definitions:
```typescript
export interface SessionStats {
  tokenCount: number;
  contextWindowSize: number;
  contextPct: number;      // 0–100
  costUsd?: number;
  model: string;
  thinkingLevel: ThinkingLevel;
  cwd: string;
  gitBranch?: string;
  sessionName?: string;
}

export interface FooterEntry {
  key: string;
  text: string;
}
```

- [ ] **Step 2: Add `sendGetSessionStats()` to `client.ts`**

In `src/pi-rpc/client.ts`, add alongside existing send* helpers:
```typescript
async sendGetSessionStats(): Promise<SessionStats> {
  return this.send<SessionStats>({ type: "get_session_stats" });
}
```

- [ ] **Step 3: Write the failing tests**

Create `tests/footer.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { Footer } from "../src/ui/Footer";
import type { SessionStats, FooterEntry } from "../src/pi-rpc/types";

const baseStats: SessionStats = {
  tokenCount: 1000,
  contextWindowSize: 10000,
  contextPct: 10,
  costUsd: 0.005,
  model: "claude-3-7-sonnet",
  thinkingLevel: "low",
  cwd: "/work",
  gitBranch: "main",
  sessionName: "my-session",
};

describe("Footer", () => {
  it("renders cwd and session name on line 1", () => {
    render(<Footer stats={baseStats} footerEntries={[]} />);
    expect(screen.getByText(/\/work/)).toBeDefined();
    expect(screen.getByText(/my-session/)).toBeDefined();
  });

  it("renders token count and model on line 2", () => {
    render(<Footer stats={baseStats} footerEntries={[]} />);
    expect(screen.getByText(/1000/)).toBeDefined();
    expect(screen.getByText(/claude-3-7-sonnet/)).toBeDefined();
  });

  it("colours context% yellow above 70%", () => {
    const stats = { ...baseStats, contextPct: 75 };
    const { container } = render(<Footer stats={stats} footerEntries={[]} />);
    const pctEl = container.querySelector("[data-testid='ctx-pct']");
    expect(pctEl?.getAttribute("style")).toContain("var(--ctx-warn)");
  });

  it("colours context% red above 90%", () => {
    const stats = { ...baseStats, contextPct: 92 };
    const { container } = render(<Footer stats={stats} footerEntries={[]} />);
    const pctEl = container.querySelector("[data-testid='ctx-pct']");
    expect(pctEl?.getAttribute("style")).toContain("var(--ctx-crit)");
  });

  it("renders extension footer entries on line 3", () => {
    const entries: FooterEntry[] = [{ key: "a", text: "status: idle" }];
    render(<Footer stats={baseStats} footerEntries={entries} />);
    expect(screen.getByText(/status: idle/)).toBeDefined();
  });
});
```

- [ ] **Step 4: Run test to verify it fails**

```
npx vitest run tests/footer.test.ts
```
Expected: FAIL — `Footer` not found.

- [ ] **Step 5: Create `src/ui/Footer.tsx`**

```typescript
import type { SessionStats, FooterEntry } from "../pi-rpc/types";

interface FooterProps {
  stats: SessionStats | undefined;
  footerEntries: FooterEntry[];
}

function ctxColor(pct: number): string {
  if (pct >= 90) return "var(--ctx-crit)";
  if (pct >= 70) return "var(--ctx-warn)";
  return "var(--ctx-ok)";
}

export function Footer({ stats, footerEntries }: FooterProps) {
  const lineStyle = {
    fontSize: "0.78em",
    lineHeight: "1.4",
    color: "var(--fg-dim)",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap" as const,
  };

  return (
    <div
      className="chat-footer"
      style={{
        borderTop: "1px solid var(--border)",
        background: "var(--bg-elevated)",
        padding: "2px 8px",
        fontFamily: "monospace",
      }}
    >
      {stats ? (
        <>
          <div style={lineStyle}>
            {stats.cwd}
            {stats.gitBranch ? `  ${stats.gitBranch}` : ""}
            {stats.sessionName ? `  ${stats.sessionName}` : ""}
          </div>
          <div style={lineStyle}>
            <span>{stats.tokenCount}</span>
            {" / "}
            <span
              data-testid="ctx-pct"
              style={{ color: ctxColor(stats.contextPct) }}
            >
              {stats.contextPct}%
            </span>
            {stats.costUsd !== undefined ? `  $${stats.costUsd.toFixed(4)}` : ""}
            {`  ${stats.model}  [${stats.thinkingLevel}]`}
          </div>
          {footerEntries.length > 0 && (
            <div style={{ ...lineStyle, color: "var(--fg-muted)" }}>
              {[...footerEntries]
                .sort((a, b) => a.key.localeCompare(b.key))
                .map((e) => e.text)
                .join("  ")}
            </div>
          )}
        </>
      ) : (
        <div style={lineStyle}>initialising…</div>
      )}
    </div>
  );
}
```

- [ ] **Step 6: Wire `Footer` into `ChatView`**

In `src/ui/ChatView.tsx`:
- Add state: `const [sessionStats, setSessionStats] = useState<SessionStats | undefined>(undefined);`
- Add state: `const [footerEntries, setFooterEntries] = useState<FooterEntry[]>([]);`
- Add a `useEffect` that calls `client.sendGetSessionStats()` once on mount and again on `agent_end` event (session stats change after a turn). Store result in `setSessionStats`. On failure, leave stats as `undefined` (footer shows "initialising…").
- Replace the inline `<div className="status"…>` status line with `<Footer stats={sessionStats} footerEntries={footerEntries} />`.
- Export a `setFooterEntries` prop (optional, for Phase 9) following the same pattern as `onSetTitle`.

- [ ] **Step 7: Run tests**

```
npx vitest run tests/footer.test.ts
npm test
```
Expected: all PASS.

- [ ] **Step 8: Commit**

```bash
git add src/ui/Footer.tsx tests/footer.test.ts src/pi-rpc/types.ts src/pi-rpc/client.ts src/ui/ChatView.tsx
git commit -m "feat(ui): Footer component — 3-line status bar, context% colour coding, extension entries"
```

---

## Task 5: WorkingIndicator Component

**Files:**
- Create: `src/ui/WorkingIndicator.tsx`
- Create: `tests/working-indicator.test.ts`
- Modify: `src/ui/ChatView.tsx` — render `<WorkingIndicator>`; lift `workingMessage` state

**Goal:** Animated (Unicode spinner) working message shown during streaming; hidden otherwise. Extensions override message via `setWorkingMessage`.

- [ ] **Step 1: Write the failing tests**

Create `tests/working-indicator.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { WorkingIndicator } from "../src/ui/WorkingIndicator";

describe("WorkingIndicator", () => {
  it("renders nothing when not streaming", () => {
    const { container } = render(<WorkingIndicator streaming={false} message={undefined} />);
    expect(container.firstChild).toBeNull();
  });

  it("renders default message when streaming with no override", () => {
    render(<WorkingIndicator streaming={true} message={undefined} />);
    expect(screen.getByText(/thinking/i)).toBeDefined();
  });

  it("renders custom message when set", () => {
    render(<WorkingIndicator streaming={true} message="searching codebase…" />);
    expect(screen.getByText("searching codebase…")).toBeDefined();
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```
npx vitest run tests/working-indicator.test.ts
```
Expected: FAIL.

- [ ] **Step 3: Create `src/ui/WorkingIndicator.tsx`**

```typescript
import { useEffect, useState } from "react";

const FRAMES = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

interface WorkingIndicatorProps {
  streaming: boolean;
  message: string | undefined;
}

export function WorkingIndicator({ streaming, message }: WorkingIndicatorProps) {
  const [frame, setFrame] = useState(0);

  useEffect(() => {
    if (!streaming) return;
    const id = setInterval(() => setFrame((f) => (f + 1) % FRAMES.length), 100);
    return () => clearInterval(id);
  }, [streaming]);

  if (!streaming) return null;

  return (
    <div
      className="working-indicator"
      aria-live="polite"
      style={{
        display: "flex",
        alignItems: "center",
        gap: "6px",
        padding: "2px 8px",
        height: "24px",
        fontSize: "0.8em",
        color: "var(--fg-dim)",
        fontFamily: "monospace",
        borderTop: "1px solid var(--border)",
      }}
    >
      <span aria-hidden="true">{FRAMES[frame]}</span>
      <span>{message ?? "thinking…"}</span>
    </div>
  );
}
```

- [ ] **Step 4: Wire `WorkingIndicator` into `ChatView`**

In `src/ui/ChatView.tsx`:
- Add state: `const [workingMessage, setWorkingMessage] = useState<string | undefined>(undefined);`
- Import `WorkingIndicator` and add `<WorkingIndicator streaming={isStreaming} message={workingMessage} />` below `<MessageList>`.
- On `agent_end`, clear `workingMessage` back to `undefined`.
- Export `onSetWorkingMessage` optional prop for Phase 9.

- [ ] **Step 5: Run tests**

```
npx vitest run tests/working-indicator.test.ts
npm test
```
Expected: all PASS.

- [ ] **Step 6: Commit**

```bash
git add src/ui/WorkingIndicator.tsx tests/working-indicator.test.ts src/ui/ChatView.tsx
git commit -m "feat(ui): WorkingIndicator — Unicode spinner, extension-overridable message"
```

---

## Task 6: WidgetSlot Component

**Files:**
- Create: `src/ui/WidgetSlot.tsx`
- Create: `tests/widget-slot.test.ts`
- Modify: `src/ui/ChatView.tsx` — render `<WidgetSlot>` above and below Editor; lift `widgets` state

**Goal:** Renders key-sorted extension widgets above and/or below the editor. Zero height when empty.

- [ ] **Step 1: Write the failing tests**

Create `tests/widget-slot.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { WidgetSlot } from "../src/ui/WidgetSlot";

describe("WidgetSlot", () => {
  it("renders nothing when no widgets", () => {
    const { container } = render(<WidgetSlot widgets={[]} />);
    // The slot itself renders but with no content rows
    expect(container.querySelectorAll(".widget-row").length).toBe(0);
  });

  it("renders widget lines", () => {
    render(<WidgetSlot widgets={[{ key: "a", lines: ["line 1", "line 2"] }]} />);
    expect(screen.getByText("line 1")).toBeDefined();
    expect(screen.getByText("line 2")).toBeDefined();
  });

  it("sorts widgets by key", () => {
    render(<WidgetSlot widgets={[
      { key: "z", lines: ["zz"] },
      { key: "a", lines: ["aa"] },
    ]} />);
    const rows = document.querySelectorAll(".widget-row");
    expect(rows[0].textContent).toBe("aa");
    expect(rows[1].textContent).toBe("zz");
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```
npx vitest run tests/widget-slot.test.ts
```
Expected: FAIL.

- [ ] **Step 3: Create `src/ui/WidgetSlot.tsx`**

```typescript
export interface Widget {
  key: string;
  lines: string[];
}

interface WidgetSlotProps {
  widgets: Widget[];
}

export function WidgetSlot({ widgets }: WidgetSlotProps) {
  const sorted = [...widgets].sort((a, b) => a.key.localeCompare(b.key));
  if (sorted.length === 0) return null;

  return (
    <div
      className="widget-slot"
      style={{
        borderTop: "1px solid var(--border)",
        padding: "2px 8px",
        fontFamily: "monospace",
        fontSize: "0.8em",
        color: "var(--fg-dim)",
      }}
    >
      {sorted.flatMap((w) =>
        w.lines.map((line, i) => (
          <div key={`${w.key}-${i}`} className="widget-row">
            {line}
          </div>
        ))
      )}
    </div>
  );
}
```

- [ ] **Step 4: Wire `WidgetSlot` into `ChatView`**

In `src/ui/ChatView.tsx`:
- Add state: `const [widgetsAbove, setWidgetsAbove] = useState<Widget[]>([]);`
- Add state: `const [widgetsBelow, setWidgetsBelow] = useState<Widget[]>([]);`
- Import `WidgetSlot` and add `<WidgetSlot widgets={widgetsAbove} />` between WorkingIndicator and Editor; `<WidgetSlot widgets={widgetsBelow} />` between Editor and Footer.
- Export `onSetWidgets` optional prop for Phase 9 (Phase 9 Task 7 wires `setWidget` → this prop).

Final `ChatView` layout order (top to bottom):
1. `<Header>`
2. `<MessageList>`
3. `<WorkingIndicator>`
4. `<WidgetSlot widgets={widgetsAbove} />`
5. `<Editor>`
6. `<WidgetSlot widgets={widgetsBelow} />`
7. `<Footer>`

- [ ] **Step 5: Run tests**

```
npx vitest run tests/widget-slot.test.ts
npm test
```
Expected: all PASS.

- [ ] **Step 6: Commit**

```bash
git add src/ui/WidgetSlot.tsx tests/widget-slot.test.ts src/ui/ChatView.tsx
git commit -m "feat(ui): WidgetSlot — above/below-editor extension widget surface"
```

---

## Task 7: Playwright Journey Tests + UX Review

**Files:**
- Create: `tests/e2e/chatview-foundations.spec.ts`

**Goal:** Journey-level Playwright test covering the ChatView foundations layout; also serves as the UX review checkpoint.

- [ ] **Step 1: Write E2E tests**

Create `tests/e2e/chatview-foundations.spec.ts`:
```typescript
import { test, expect } from "@playwright/test";

test.describe("ChatView foundations layout", () => {
  test("header, footer, working indicator are present on boot", async ({ page }) => {
    await page.goto("/");
    // Header exists
    await expect(page.locator(".chat-header")).toBeVisible();
    // Footer exists
    await expect(page.locator(".chat-footer")).toBeVisible();
    // Working indicator hidden when not streaming
    await expect(page.locator(".working-indicator")).not.toBeVisible();
  });

  test("working indicator visible during streaming", async ({ page }) => {
    await page.goto("/");
    const editor = page.locator("textarea");
    await editor.fill("hello");
    await editor.press("Enter");
    // Should appear briefly while mock LLM streams
    await expect(page.locator(".working-indicator")).toBeVisible({ timeout: 3000 });
  });

  test("footer shows context% with no colour crit at boot", async ({ page }) => {
    await page.goto("/");
    const pct = page.locator("[data-testid='ctx-pct']");
    // At boot, context is low — should not show crit colour
    await expect(pct).not.toHaveCSS("color", /var\(--ctx-crit\)/);
  });

  test("widget slots are absent when no widgets set", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".widget-slot")).not.toBeVisible();
  });
});
```

- [ ] **Step 2: Run E2E tests**

```
npm run test:e2e -- --grep "ChatView foundations"
```
Expected: all PASS (layout tests are structural, not behaviour-dependent).

- [ ] **Step 3: UX review checklist**

Before committing, manually verify against `docs/ux/phase-8-chatview-design.md`:
- [ ] Header height is 44px
- [ ] Footer has monospace font
- [ ] WorkingIndicator animates (Unicode spinner) during a mock stream
- [ ] WidgetSlot renders nothing (no visible border) when empty
- [ ] All interactive elements have ≥44px touch targets
- [ ] Theme tokens are applied (dark background, correct fg colours)

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/chatview-foundations.spec.ts
git commit -m "test(e2e): ChatView foundations journey tests + UX review pass"
```

---

## Summary

Phase 8a delivers 6 tasks producing the foundation surfaces for Phase 8b (MessageList/renderers) and Phase 9 (ExtensionUIHost dependent methods).

**Estimated effort:** 2–3 days for an engineer familiar with React.

**Interfaces exported for Phase 9:**
- `ChatViewProps.onSetTitle`, `onSetWorkingMessage`, `onSetFooterEntries`, `onSetWidgets` — optional callback-registrar props; Phase 9 wires them.
- `Header`, `Footer`, `WorkingIndicator`, `WidgetSlot` — importable components for Phase 9's E2E tests.

**Interfaces exported for Phase 8b:**
- `ChatView`'s `MessageList` slot — Phase 8b replaces the flat `ChatMessage[]` type with a richer `ChatEntry` union.
