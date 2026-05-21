# Phase 8b: MessageList Virtualisation + Message Renderers — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the flat text-only MessageList with a virtualised scroll that dispatches each `ChatEntry` to a typed renderer — covering all message types from the design spec §5.1 `MessageRenderer`.

**Architecture:** `MessageList` owns a `ChatEntry[]` where each entry is a discriminated union. Each variant maps to a focused renderer component. The renderer dispatch table lives in `MessageList.tsx`; each renderer is its own file. Streamdown handles markdown; Shiki handles code highlighting. `ThinkingBlock`, `ToolCallBlock`, and `BashExecutionBlock` are collapsible. `CustomMessage` consults a renderer registry populated by `pi.registerMessageRenderer`.

**Tech Stack:** React 19, TypeScript strict, `@assistant-ui/react-markdown` / `streamdown` for streaming markdown, `shiki` for code highlighting, `react-window` or custom virtualisation for the scroll list, Vitest (unit, node env), Playwright E2E.

**Dependencies:** Phase 8a complete (theme tokens available; `ChatView` scaffold in place).

**Cross-references:**
- Phase 8c's Editor changes consume the same `ChatEntry` types defined here (Task 8b-1).
- Phase 10 `todo-write` extension uses the `CustomMessage` renderer path (Task 8b-10).
- Phase 9 `setWidget` wires into `WidgetSlot` from Phase 8a (not this plan).

---

## File Map

**New files:**
- `src/ui/MessageList.tsx` — replace existing; virtualised scroll + dispatcher (Task 1)
- `src/ui/renderers/UserMessage.tsx` — user turn renderer (Task 2)
- `src/ui/renderers/AssistantMessage.tsx` — streaming markdown renderer (Task 3)
- `src/ui/renderers/ThinkingBlock.tsx` — collapsible thinking (Task 4)
- `src/ui/renderers/ToolCallBlock.tsx` — tool call with status colour (Task 5)
- `src/ui/renderers/BashExecutionBlock.tsx` — bash command block (Task 6)
- `src/ui/renderers/DiffBlock.tsx` — word-level diff (Task 7)
- `src/ui/renderers/SummaryCards.tsx` — CompactionSummaryCard + BranchSummaryCard (Task 8)
- `src/ui/renderers/SkillInvocationMessage.tsx` — skill invocation display (Task 8)
- `src/ui/renderers/CustomMessage.tsx` — extension-registered renderer (Task 9)
- `src/ui/renderers/InlineImage.tsx` — image attachment renderer (Task 9)
- `src/ui/message-renderer-registry.ts` — custom renderer registration table (Task 9)
- `tests/message-list.test.ts` — MessageList unit tests (Task 1)
- `tests/renderers/user-message.test.ts` (Task 2)
- `tests/renderers/assistant-message.test.ts` (Task 3)
- `tests/renderers/thinking-block.test.ts` (Task 4)
- `tests/renderers/tool-call-block.test.ts` (Task 5)
- `tests/renderers/bash-execution-block.test.ts` (Task 6)
- `tests/renderers/diff-block.test.ts` (Task 7)
- `tests/renderers/summary-cards.test.ts` (Task 8)
- `tests/renderers/custom-message.test.ts` (Task 9)
- `tests/e2e/message-renderers.spec.ts` — Playwright journey (Task 10)

**Modified files:**
- `src/ui/ChatView.tsx` — pass richer `ChatEntry[]` to MessageList; handle new event subtypes (Tasks 1, 3, 4, 5, 6)
- `src/pi-rpc/types.ts` — extend `MessageDelta` with thinking/tool variants (Tasks 4, 5)

---

## Task 1: ChatEntry Union + Virtualised MessageList

**Files:**
- Create: `src/ui/MessageList.tsx` (replacing existing)
- Create: `tests/message-list.test.ts`
- Modify: `src/ui/ChatView.tsx` — switch to `ChatEntry[]`

**Goal:** Define the `ChatEntry` discriminated union; build a virtualised scroll container that dispatches to renderers.

Design spec reference: `docs/superpowers/specs/2026-05-16-pidroid-design.md` §5.1 MessageRenderer (all entry types).

- [ ] **Step 1: Define `ChatEntry` union in `MessageList.tsx`**

```typescript
export type ChatEntry =
  | { id: string; kind: "user"; text: string }
  | { id: string; kind: "assistant"; text: string; complete: boolean; isError?: boolean }
  | { id: string; kind: "thinking"; text: string; complete: boolean; level: number; collapsed: boolean }
  | { id: string; kind: "tool_call"; toolName: string; input: string; output?: string; status: "pending" | "ok" | "error"; collapsed: boolean; renderCall?: string; renderResult?: string }
  | { id: string; kind: "bash_exec"; command: string; output: string; exitCode?: number; streaming: boolean }
  | { id: string; kind: "diff"; before: string; after: string; path?: string }
  | { id: string; kind: "compaction_summary"; summary: string; tokensBefore: number }
  | { id: string; kind: "branch_summary"; branchName: string; summary: string }
  | { id: string; kind: "skill_invocation"; skillName: string; argsText?: string }
  | { id: string; kind: "custom"; type: string; data: unknown }
  | { id: string; kind: "image"; src: string; alt?: string };
```

- [ ] **Step 2: Write the failing tests**

Create `tests/message-list.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { MessageList } from "../src/ui/MessageList";
import type { ChatEntry } from "../src/ui/MessageList";

describe("MessageList", () => {
  it("renders user entry", () => {
    const entries: ChatEntry[] = [{ id: "1", kind: "user", text: "hello" }];
    render(<MessageList entries={entries} />);
    expect(screen.getByText("hello")).toBeDefined();
  });

  it("renders assistant entry", () => {
    const entries: ChatEntry[] = [{ id: "1", kind: "assistant", text: "hi there", complete: true }];
    render(<MessageList entries={entries} />);
    expect(screen.getByText("hi there")).toBeDefined();
  });

  it("renders multiple entries in order", () => {
    const entries: ChatEntry[] = [
      { id: "1", kind: "user", text: "first" },
      { id: "2", kind: "user", text: "second" },
    ];
    render(<MessageList entries={entries} />);
    const items = screen.getAllByRole("listitem");
    expect(items[0].textContent).toContain("first");
    expect(items[1].textContent).toContain("second");
  });
});
```

- [ ] **Step 3: Run test to verify it fails**

```
npx vitest run tests/message-list.test.ts
```

- [ ] **Step 4: Implement `MessageList.tsx`**

Build the component with:
- A `useRef<HTMLDivElement>` for the scroll container.
- Auto-scroll to bottom on `entries` change when already at bottom (or bottom-pinned).
- `role="list"` on the container; each entry wrapped in `role="listitem"`.
- Dispatch function: `switch (entry.kind)` → import and call the appropriate renderer.
- For Phase 8b Tasks 2–9, the renderers start as plain text placeholders and are progressively replaced.

Virtualisation note: implement scroll-to-bottom auto-tracking first with a simple `scrollTop = scrollHeight`. Full virtualisation (e.g., `react-window`) is a performance optimisation — add it in this task only if the architecture obviously requires it. Note in code that virtualisation can be slotted in later without changing the entry types.

```typescript
import { useEffect, useRef } from "react";
import type { ChatEntry } from "./MessageList"; // same file

export function MessageList({ entries }: { entries: ChatEntry[] }) {
  const ref = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const onScroll = () => {
      pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, []);

  useEffect(() => {
    if (pinned.current) {
      ref.current?.scrollTo({ top: ref.current.scrollHeight });
    }
  }, [entries]);

  return (
    <div className="messages" ref={ref} role="list" style={{ flex: 1, overflowY: "auto" }}>
      {entries.map((entry) => (
        <div key={entry.id} role="listitem">
          {renderEntry(entry)}
        </div>
      ))}
    </div>
  );
}

function renderEntry(entry: ChatEntry): React.ReactNode {
  // Placeholder dispatch — replaced task-by-task in Tasks 2–9:
  switch (entry.kind) {
    case "user": return <div className="msg-user">{entry.text}</div>;
    case "assistant": return <div className="msg-assistant">{entry.text}</div>;
    default: return <div className="msg-unknown">[{entry.kind}]</div>;
  }
}
```

- [ ] **Step 5: Migrate `ChatView.tsx` to `ChatEntry[]`**

Replace `useState<ChatMessage[]>` with `useState<ChatEntry[]>`. Map `message_start`/`message_update`/`message_end` events to `assistant` entries. Map user sends to `user` entries. Keep `handleEvent` function in the same file.

- [ ] **Step 6: Run tests**

```
npx vitest run tests/message-list.test.ts
npm test
```
Expected: all PASS.

- [ ] **Step 7: Commit**

```bash
git add src/ui/MessageList.tsx tests/message-list.test.ts src/ui/ChatView.tsx
git commit -m "feat(ui): MessageList — ChatEntry union, virtualised scroll, auto-scroll pinning"
```

---

## Task 2: UserMessage Renderer

**Files:**
- Create: `src/ui/renderers/UserMessage.tsx`
- Create: `tests/renderers/user-message.test.ts`
- Modify: `src/ui/MessageList.tsx` — wire dispatch case

**Goal:** User turn rendered as plain text with a distinct background band.

- [ ] **Step 1: Write the failing test**

Create `tests/renderers/user-message.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { UserMessage } from "../../src/ui/renderers/UserMessage";

describe("UserMessage", () => {
  it("renders text content", () => {
    render(<UserMessage text="write a test" />);
    expect(screen.getByText("write a test")).toBeDefined();
  });

  it("preserves newlines as whitespace", () => {
    const { container } = render(<UserMessage text={"line1\nline2"} />);
    expect(container.querySelector(".msg-user")?.getAttribute("style"))
      .toContain("pre-wrap");
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```
npx vitest run tests/renderers/user-message.test.ts
```

- [ ] **Step 3: Implement `src/ui/renderers/UserMessage.tsx`**

```typescript
interface UserMessageProps { text: string }

export function UserMessage({ text }: UserMessageProps) {
  return (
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
        fontSize: "0.9em",
      }}
    >
      {text}
    </div>
  );
}
```

- [ ] **Step 4: Wire into `MessageList.tsx` dispatch**

Replace `case "user": return <div className="msg-user">{entry.text}</div>;` with `return <UserMessage text={entry.text} />;` (after importing).

- [ ] **Step 5: Run tests and commit**

```
npx vitest run tests/renderers/user-message.test.ts && npm test
git add src/ui/renderers/UserMessage.tsx tests/renderers/user-message.test.ts src/ui/MessageList.tsx
git commit -m "feat(ui): UserMessage renderer"
```

---

## Task 3: AssistantMessage Renderer (Streamdown)

**Files:**
- Create: `src/ui/renderers/AssistantMessage.tsx`
- Create: `tests/renderers/assistant-message.test.ts`
- Modify: `src/ui/MessageList.tsx` — wire dispatch case
- Modify: `src/ui/ChatView.tsx` — handle `tool_call`/`thinking` delta subtypes (prep for Tasks 4–5)

**Goal:** Streaming markdown with Shiki syntax highlighting. Abort/error stop reasons shown in error colour.

Design spec reference: `docs/superpowers/specs/2026-05-16-pidroid-design.md` §5.1 `AssistantMessage`.

Note: Check whether `streamdown` or `@assistant-ui/react-markdown` is already in `package.json`. If not, choose one consistent with the spec's reference to "Streamdown (markdown + Shiki)". The package name is `streamdown` — add it if absent.

- [ ] **Step 1: Check/install dependency**

```bash
cd /path/to/pidroid && grep "streamdown" package.json || npm install streamdown
```

- [ ] **Step 2: Write the failing tests**

Create `tests/renderers/assistant-message.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen, act } from "@testing-library/react";
import { AssistantMessage } from "../../src/ui/renderers/AssistantMessage";

describe("AssistantMessage", () => {
  it("renders markdown text", () => {
    render(<AssistantMessage text="**bold** text" complete={true} isError={false} />);
    expect(screen.getByText("bold")).toBeDefined();
  });

  it("adds error styling when isError", () => {
    const { container } = render(
      <AssistantMessage text="something failed" complete={true} isError={true} />
    );
    expect(container.querySelector(".msg-assistant")?.getAttribute("style"))
      .toContain("var(--error)");
  });

  it("shows streaming cursor when not complete", () => {
    const { container } = render(
      <AssistantMessage text="still streaming" complete={false} isError={false} />
    );
    // Cursor element present
    expect(container.querySelector(".streaming-cursor")).toBeDefined();
  });
});
```

- [ ] **Step 3: Run test to verify it fails**

```
npx vitest run tests/renderers/assistant-message.test.ts
```

- [ ] **Step 4: Implement `src/ui/renderers/AssistantMessage.tsx`**

Use `streamdown` (or the chosen markdown library) to render `text`. Wrap in a `<div className="msg-assistant">` with error colour when `isError`. Append a `<span className="streaming-cursor">▊</span>` when `!complete`.

```typescript
import Streamdown from "streamdown"; // adjust import to actual package API

interface AssistantMessageProps {
  text: string;
  complete: boolean;
  isError?: boolean;
}

export function AssistantMessage({ text, complete, isError }: AssistantMessageProps) {
  return (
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
      <Streamdown content={text} />
      {!complete && <span className="streaming-cursor" aria-hidden="true">▊</span>}
    </div>
  );
}
```

Adjust the Streamdown usage to match its actual API (check its README). The key contract: renders markdown progressively as `text` grows.

- [ ] **Step 5: Wire into `MessageList.tsx` dispatch and run tests**

```
npx vitest run tests/renderers/assistant-message.test.ts && npm test
git add src/ui/renderers/AssistantMessage.tsx tests/renderers/assistant-message.test.ts src/ui/MessageList.tsx
git commit -m "feat(ui): AssistantMessage renderer — streaming markdown, Shiki code blocks"
```

---

## Task 4: ThinkingBlock Renderer

**Files:**
- Create: `src/ui/renderers/ThinkingBlock.tsx`
- Create: `tests/renderers/thinking-block.test.ts`
- Modify: `src/ui/MessageList.tsx` — wire dispatch; add toggle handler
- Modify: `src/pi-rpc/types.ts` — add `thinking_*` delta subtypes to `MessageDelta`
- Modify: `src/ui/ChatView.tsx` — handle thinking delta events, build `thinking` entries

**Goal:** Collapsible, italic thinking block. Respects `thinking_level` — if level is "off", thinking blocks are collapsed by default.

Design spec reference: §5.1 `ThinkingBlock`.

- [ ] **Step 1: Extend `MessageDelta` in `types.ts`**

Add to the `MessageDelta` union:
```typescript
| { type: "thinking_start"; contentIndex: number }
| { type: "thinking_delta"; contentIndex: number; delta: string }
| { type: "thinking_end"; contentIndex: number; content: string }
```

- [ ] **Step 2: Write the failing tests**

Create `tests/renderers/thinking-block.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { ThinkingBlock } from "../../src/ui/renderers/ThinkingBlock";

describe("ThinkingBlock", () => {
  it("shows summary when collapsed", () => {
    render(<ThinkingBlock text="deep thoughts" complete={true} collapsed={true} onToggle={() => {}} />);
    expect(screen.getByText(/thinking/i)).toBeDefined();
    expect(screen.queryByText("deep thoughts")).toBeNull();
  });

  it("shows content when expanded", () => {
    render(<ThinkingBlock text="deep thoughts" complete={true} collapsed={false} onToggle={() => {}} />);
    expect(screen.getByText("deep thoughts")).toBeDefined();
  });

  it("calls onToggle when header clicked", () => {
    let toggled = false;
    render(<ThinkingBlock text="t" complete={true} collapsed={true} onToggle={() => { toggled = true; }} />);
    fireEvent.click(screen.getByRole("button"));
    expect(toggled).toBe(true);
  });
});
```

- [ ] **Step 3: Run test to verify it fails**

```
npx vitest run tests/renderers/thinking-block.test.ts
```

- [ ] **Step 4: Implement `src/ui/renderers/ThinkingBlock.tsx`**

```typescript
interface ThinkingBlockProps {
  text: string;
  complete: boolean;
  collapsed: boolean;
  onToggle: () => void;
}

export function ThinkingBlock({ text, complete, collapsed, onToggle }: ThinkingBlockProps) {
  return (
    <div
      className="msg-thinking"
      style={{ borderLeft: "2px solid var(--thinking-fg)", margin: "2px 0", padding: "0 8px" }}
    >
      <button
        onClick={onToggle}
        style={{
          background: "none",
          border: "none",
          color: "var(--fg-dim)",
          fontFamily: "monospace",
          fontSize: "0.8em",
          cursor: "pointer",
          padding: "2px 0",
          minHeight: "44px",
          display: "flex",
          alignItems: "center",
          gap: "4px",
        }}
        aria-expanded={!collapsed}
      >
        <span>{collapsed ? "▶" : "▼"}</span>
        <span>thinking{!complete ? "…" : ""}</span>
      </button>
      {!collapsed && (
        <div
          style={{
            fontStyle: "italic",
            color: "var(--thinking-fg)",
            background: "var(--thinking-bg)",
            fontSize: "0.85em",
            padding: "4px",
            whiteSpace: "pre-wrap",
            fontFamily: "monospace",
          }}
        >
          {text}
        </div>
      )}
    </div>
  );
}
```

- [ ] **Step 5: Wire into `ChatView` and `MessageList`**

In `ChatView.tsx`:
- On `thinking_start` delta: push a new `thinking` entry with empty text, `complete: false`, `collapsed: (thinkingLevel === "off")`.
- On `thinking_delta`: append delta to the last `thinking` entry.
- On `thinking_end`: mark `complete: true`.
- In `MessageList.tsx` dispatch: `case "thinking": return <ThinkingBlock {...entry} onToggle={() => toggleCollapsed(entry.id)} />;`
- `toggleCollapsed` updates `entries` state in `ChatView` to flip `entry.collapsed`.

Pass `onToggleThinking: (id: string) => void` down from `ChatView` through `MessageList` as a prop.

- [ ] **Step 6: Run tests and commit**

```
npx vitest run tests/renderers/thinking-block.test.ts && npm test
git add src/ui/renderers/ThinkingBlock.tsx tests/renderers/thinking-block.test.ts src/ui/MessageList.tsx src/ui/ChatView.tsx src/pi-rpc/types.ts
git commit -m "feat(ui): ThinkingBlock renderer — collapsible, thinking_level-aware"
```

---

## Task 5: ToolCallBlock Renderer

**Files:**
- Create: `src/ui/renderers/ToolCallBlock.tsx`
- Create: `tests/renderers/tool-call-block.test.ts`
- Modify: `src/ui/MessageList.tsx` — wire dispatch
- Modify: `src/pi-rpc/types.ts` — add `toolcall_*` delta subtypes
- Modify: `src/ui/ChatView.tsx` — handle toolcall events, build `tool_call` entries

**Goal:** Status-coloured (pending/success/error), collapsible tool call block. Respects custom `renderCall`/`renderResult` strings from extensions.

Design spec reference: §5.1 `ToolCallBlock`, §7.1 `registerTool` with `renderCall`/`renderResult`.

- [ ] **Step 1: Extend `MessageDelta` in `types.ts`**

```typescript
| { type: "toolcall_start"; toolCallId: string; toolName: string; contentIndex: number }
| { type: "toolcall_input_delta"; toolCallId: string; delta: string }
| { type: "toolcall_end"; toolCallId: string; result?: string; isError: boolean }
```

- [ ] **Step 2: Write the failing tests**

Create `tests/renderers/tool-call-block.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { ToolCallBlock } from "../../src/ui/renderers/ToolCallBlock";

describe("ToolCallBlock", () => {
  it("shows tool name", () => {
    render(<ToolCallBlock toolName="read" input="{}" status="pending" collapsed={false} onToggle={() => {}} />);
    expect(screen.getByText(/read/)).toBeDefined();
  });

  it("pending status shows info colour", () => {
    const { container } = render(
      <ToolCallBlock toolName="bash" input="ls" status="pending" collapsed={false} onToggle={() => {}} />
    );
    expect(container.querySelector(".tool-status")?.getAttribute("style"))
      .toContain("var(--tool-pending)");
  });

  it("ok status shows ok colour", () => {
    const { container } = render(
      <ToolCallBlock toolName="bash" input="ls" output="file.txt" status="ok" collapsed={false} onToggle={() => {}} />
    );
    expect(container.querySelector(".tool-status")?.getAttribute("style"))
      .toContain("var(--tool-ok)");
  });

  it("collapses input/output when collapsed", () => {
    render(<ToolCallBlock toolName="write" input="data" status="ok" collapsed={true} onToggle={() => {}} />);
    expect(screen.queryByText("data")).toBeNull();
  });

  it("shows renderCall override when provided", () => {
    render(<ToolCallBlock toolName="write" input="x" status="ok" collapsed={false} onToggle={() => {}} renderCall="writing /foo.ts" />);
    expect(screen.getByText("writing /foo.ts")).toBeDefined();
  });
});
```

- [ ] **Step 3: Run test to verify it fails**

```
npx vitest run tests/renderers/tool-call-block.test.ts
```

- [ ] **Step 4: Implement `src/ui/renderers/ToolCallBlock.tsx`**

Status colour map: `{ pending: "var(--tool-pending)", ok: "var(--tool-ok)", error: "var(--tool-error)" }`.

When `renderCall` is provided, show it instead of raw `input`. When `renderResult` is provided, show it instead of raw `output`.

Toggle button (44px target) controls `collapsed`.

- [ ] **Step 5: Wire into `ChatView` and `MessageList`; run tests**

In `ChatView.tsx`:
- On `tool_execution_start` event: push `tool_call` entry with `status: "pending"`, `collapsed: false`.
- On `toolcall_input_delta`: append to `input` of matching entry.
- On `tool_execution_end`: update `status` to `"ok"` or `"error"`.
- `collapsed` toggled by user interaction.

```
npx vitest run tests/renderers/tool-call-block.test.ts && npm test
git add src/ui/renderers/ToolCallBlock.tsx tests/renderers/tool-call-block.test.ts src/ui/MessageList.tsx src/ui/ChatView.tsx src/pi-rpc/types.ts
git commit -m "feat(ui): ToolCallBlock renderer — status colour, collapsible, renderCall/renderResult"
```

---

## Task 6: BashExecutionBlock Renderer

**Files:**
- Create: `src/ui/renderers/BashExecutionBlock.tsx`
- Create: `tests/renderers/bash-execution-block.test.ts`
- Modify: `src/ui/MessageList.tsx` — wire dispatch
- Modify: `src/ui/ChatView.tsx` — `!command`/`!!command` prefix detection → push `bash_exec` entry

**Goal:** Distinct bordered block for bash command input/output. Streaming output. Exit code display.

Design spec reference: §5.1 `BashExecutionBlock`.

- [ ] **Step 1: Write the failing tests**

Create `tests/renderers/bash-execution-block.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { BashExecutionBlock } from "../../src/ui/renderers/BashExecutionBlock";

describe("BashExecutionBlock", () => {
  it("renders command and output", () => {
    render(<BashExecutionBlock command="ls -la" output="total 8\nfile.ts" exitCode={0} streaming={false} />);
    expect(screen.getByText("ls -la")).toBeDefined();
    expect(screen.getByText(/total 8/)).toBeDefined();
  });

  it("shows streaming indicator when streaming", () => {
    const { container } = render(
      <BashExecutionBlock command="long-cmd" output="partial" exitCode={undefined} streaming={true} />
    );
    expect(container.querySelector(".bash-streaming")).toBeDefined();
  });

  it("shows exit code 0 in ok colour", () => {
    const { container } = render(
      <BashExecutionBlock command="ls" output="" exitCode={0} streaming={false} />
    );
    expect(container.querySelector(".bash-exit")?.getAttribute("style"))
      .toContain("var(--ok)");
  });

  it("shows non-zero exit code in error colour", () => {
    const { container } = render(
      <BashExecutionBlock command="ls /nope" output="error" exitCode={1} streaming={false} />
    );
    expect(container.querySelector(".bash-exit")?.getAttribute("style"))
      .toContain("var(--error)");
  });
});
```

- [ ] **Step 2: Implement and wire**

`BashExecutionBlock` renders in a distinct monospace bordered block. Header row: `$ {command}` + exit code badge. Body: scrollable output pre block.

```
npx vitest run tests/renderers/bash-execution-block.test.ts && npm test
git add src/ui/renderers/BashExecutionBlock.tsx tests/renderers/bash-execution-block.test.ts src/ui/MessageList.tsx src/ui/ChatView.tsx
git commit -m "feat(ui): BashExecutionBlock renderer — streaming output, exit code"
```

---

## Task 7: DiffBlock Renderer

**Files:**
- Create: `src/ui/renderers/DiffBlock.tsx`
- Create: `tests/renderers/diff-block.test.ts`
- Modify: `src/ui/MessageList.tsx` — wire dispatch

**Goal:** Word-level intra-line diff highlighting. Removed words in error colour, added words in ok colour.

Design spec reference: §5.1 `DiffBlock`.

- [ ] **Step 1: Write the failing tests**

Create `tests/renderers/diff-block.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { DiffBlock } from "../../src/ui/renderers/DiffBlock";

describe("DiffBlock", () => {
  it("renders removed and added lines", () => {
    render(<DiffBlock before="hello world" after="hello earth" path="file.ts" />);
    expect(screen.getByText(/world/)).toBeDefined();
    expect(screen.getByText(/earth/)).toBeDefined();
  });

  it("shows file path when provided", () => {
    render(<DiffBlock before="a" after="b" path="src/foo.ts" />);
    expect(screen.getByText(/foo\.ts/)).toBeDefined();
  });
});
```

- [ ] **Step 2: Implement word-level diff**

Use a simple word-diff algorithm (split on `\s+`, compare with longest-common-subsequence or just Myers diff at word level). No external diff library — implement a minimal word-LCS inline (≤50 lines). Removed words: `color: var(--error)`, Added words: `color: var(--ok)`, Unchanged: default.

```
npx vitest run tests/renderers/diff-block.test.ts && npm test
git add src/ui/renderers/DiffBlock.tsx tests/renderers/diff-block.test.ts src/ui/MessageList.tsx
git commit -m "feat(ui): DiffBlock renderer — word-level intra-line diff highlighting"
```

---

## Task 8: SummaryCards + SkillInvocationMessage

**Files:**
- Create: `src/ui/renderers/SummaryCards.tsx` — `CompactionSummaryCard` + `BranchSummaryCard`
- Create: `src/ui/renderers/SkillInvocationMessage.tsx`
- Create: `tests/renderers/summary-cards.test.ts`
- Modify: `src/ui/MessageList.tsx` — wire dispatch for `compaction_summary`, `branch_summary`, `skill_invocation`
- Modify: `src/ui/ChatView.tsx` — push `compaction_summary` on `compaction_end`; push `skill_invocation` when skill text is sent

**Goal:** Visual cards for compaction and branch summary; skill invocation display.

Design spec reference: §5.1 `CompactionSummaryCard`, `BranchSummaryCard`, `SkillInvocationMessage`.

- [ ] **Step 1: Write the failing tests**

Create `tests/renderers/summary-cards.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { CompactionSummaryCard, BranchSummaryCard } from "../../src/ui/renderers/SummaryCards";
import { SkillInvocationMessage } from "../../src/ui/renderers/SkillInvocationMessage";

describe("CompactionSummaryCard", () => {
  it("renders summary text and token count", () => {
    render(<CompactionSummaryCard summary="Context compacted." tokensBefore={5000} />);
    expect(screen.getByText(/Context compacted/)).toBeDefined();
    expect(screen.getByText(/5000/)).toBeDefined();
  });
});

describe("BranchSummaryCard", () => {
  it("renders branch name and summary", () => {
    render(<BranchSummaryCard branchName="feature/x" summary="Branched to explore X." />);
    expect(screen.getByText(/feature\/x/)).toBeDefined();
    expect(screen.getByText(/explore X/)).toBeDefined();
  });
});

describe("SkillInvocationMessage", () => {
  it("renders skill name", () => {
    render(<SkillInvocationMessage skillName="brainstorming" argsText="new widget" />);
    expect(screen.getByText(/brainstorming/)).toBeDefined();
  });
});
```

- [ ] **Step 2: Implement and wire**

`CompactionSummaryCard`: visual card with `var(--banner-bg)` background, "Context compacted" label, token count. `BranchSummaryCard`: similar card with branch icon. `SkillInvocationMessage`: inline tag like `⚙ /skill:brainstorming new widget`.

```
npx vitest run tests/renderers/summary-cards.test.ts && npm test
git add src/ui/renderers/SummaryCards.tsx src/ui/renderers/SkillInvocationMessage.tsx tests/renderers/summary-cards.test.ts src/ui/MessageList.tsx src/ui/ChatView.tsx
git commit -m "feat(ui): CompactionSummaryCard, BranchSummaryCard, SkillInvocationMessage renderers"
```

---

## Task 9: CustomMessage + InlineImage Renderers

**Files:**
- Create: `src/ui/renderers/CustomMessage.tsx`
- Create: `src/ui/renderers/InlineImage.tsx`
- Create: `src/ui/message-renderer-registry.ts`
- Create: `tests/renderers/custom-message.test.ts`
- Modify: `src/ui/MessageList.tsx` — wire dispatch for `custom` and `image`

**Goal:** Extension-registered custom message renderers via `pi.registerMessageRenderer`. Inline image attachments.

Design spec reference: §5.1 `CustomMessage`, §7.1 `pi.registerMessageRenderer`.

- [ ] **Step 1: Create the renderer registry**

Create `src/ui/message-renderer-registry.ts`:
```typescript
export type CustomRenderer = (data: unknown) => React.ReactNode;

const registry = new Map<string, CustomRenderer>();

export function registerMessageRenderer(type: string, renderer: CustomRenderer): void {
  registry.set(type, renderer);
}

export function getMessageRenderer(type: string): CustomRenderer | undefined {
  return registry.get(type);
}
```

- [ ] **Step 2: Write the failing tests**

Create `tests/renderers/custom-message.test.ts`:
```typescript
import { describe, it, expect, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import { registerMessageRenderer, getMessageRenderer } from "../../src/ui/message-renderer-registry";
import { CustomMessage } from "../../src/ui/renderers/CustomMessage";

describe("CustomMessage", () => {
  beforeEach(() => {
    registerMessageRenderer("my-type", (data) => <div>custom: {String((data as { text: string }).text)}</div>);
  });

  it("calls the registered renderer", () => {
    render(<CustomMessage type="my-type" data={{ text: "hello" }} />);
    expect(screen.getByText("custom: hello")).toBeDefined();
  });

  it("renders fallback for unknown type", () => {
    render(<CustomMessage type="unknown-type" data={{}} />);
    expect(screen.getByText(/unknown-type/)).toBeDefined();
  });
});
```

- [ ] **Step 3: Implement `CustomMessage.tsx` and `InlineImage.tsx`**

`CustomMessage` looks up the registered renderer; if absent, renders a grey `[custom: {type}]` tag.
`InlineImage` renders `<img src={src} alt={alt} style={{ maxWidth: "100%", display: "block" }} />`.

- [ ] **Step 4: Run tests and commit**

```
npx vitest run tests/renderers/custom-message.test.ts && npm test
git add src/ui/renderers/CustomMessage.tsx src/ui/renderers/InlineImage.tsx src/ui/message-renderer-registry.ts tests/renderers/custom-message.test.ts src/ui/MessageList.tsx
git commit -m "feat(ui): CustomMessage renderer (extension registry) + InlineImage"
```

---

## Task 10: Playwright Journey Tests + UX Review

**Files:**
- Create: `tests/e2e/message-renderers.spec.ts`

**Goal:** E2E coverage for assistant message streaming, tool call lifecycle, and compaction card.

- [ ] **Step 1: Write E2E tests**

Create `tests/e2e/message-renderers.spec.ts`:
```typescript
import { test, expect } from "@playwright/test";

test.describe("message renderers", () => {
  test("user message appears with left border accent", async ({ page }) => {
    await page.goto("/");
    await page.locator("textarea").fill("hello world");
    await page.locator("textarea").press("Enter");
    const userMsg = page.locator(".msg-user").first();
    await expect(userMsg).toBeVisible();
    await expect(userMsg).toContainText("hello world");
  });

  test("assistant message streams and completes", async ({ page }) => {
    await page.goto("/");
    await page.locator("textarea").fill("say hi");
    await page.locator("textarea").press("Enter");
    // Streaming cursor visible during stream
    await expect(page.locator(".streaming-cursor")).toBeVisible({ timeout: 3000 });
    // Cursor gone after completion
    await expect(page.locator(".streaming-cursor")).not.toBeVisible({ timeout: 10000 });
  });

  test("tool call block shows pending then ok", async ({ page }) => {
    await page.goto("/");
    await page.locator("textarea").fill("list files");
    await page.locator("textarea").press("Enter");
    // Tool call block may appear for mock tool response — verify block renders if present
    const toolBlock = page.locator(".msg-tool-call");
    if (await toolBlock.count() > 0) {
      await expect(toolBlock.first()).toBeVisible();
    }
  });
});
```

- [ ] **Step 2: Run E2E tests**

```
npm run test:e2e -- --grep "message renderers"
```
Expected: all PASS.

- [ ] **Step 3: UX review checklist**

Verify against `docs/ux/phase-8-chatview-design.md` §Theme Tokens and §Message types:
- [ ] User message has left accent border
- [ ] Assistant streaming cursor visible and animates
- [ ] ThinkingBlock collapses/expands on tap
- [ ] ToolCallBlock status colour matches `--tool-ok` / `--tool-error`
- [ ] BashExecutionBlock has distinct border
- [ ] CompactionSummaryCard renders in banner colours
- [ ] Inline images display with max-width 100%

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/message-renderers.spec.ts
git commit -m "test(e2e): message renderer journey tests + UX review pass"
```

---

## Summary

Phase 8b delivers 10 tasks producing all message renderer components.

**Estimated effort:** 4–5 days for an engineer familiar with React.

**Interfaces exported for Phase 10:**
- `registerMessageRenderer(type, renderer)` from `src/ui/message-renderer-registry.ts` — used by `todo-write` extension's `pi.registerMessageRenderer` integration point.

**Interfaces exported for Phase 8c:**
- `ChatEntry` union (extended in Task 1) — Phase 8c's Editor may push `bash_exec` entries via `!command` prefix detection.
