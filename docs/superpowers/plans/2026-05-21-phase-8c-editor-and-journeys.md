# Phase 8c: Editor Enhancements, Theme Switching, and Journey E2E — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Complete the ChatView with a full-featured multi-line Editor (`@file`, `/`, `!`, `!!`, image paste), EditorAutocomplete extension hook, theme switching UX, UX review across the full Phase 8 surface, and journey-level E2E tests.

**Architecture:** The existing `Editor.tsx` is extended in-place (not replaced) to avoid disrupting Phase 8a's integration. `EditorAutocomplete` is a separate module that stacks providers. The `ThemeProvider` from Phase 8a gains a `ThemeName` switcher. The `ChatView` gains `!command` / `!!command` prefix routing to the bash Pi RPC command (routing already partially exists via `slash-command-router.ts` — this plan completes it).

**Tech Stack:** React 19, TypeScript strict, Vitest (unit), Playwright E2E.

**Dependencies:**
- Phase 8a complete (theme tokens, ChatView scaffold, Header, Footer, WorkingIndicator, WidgetSlot).
- Phase 8b complete (ChatEntry union, BashExecutionBlock renderer).

**Cross-references:**
- Phase 9 Task 7 `setEditorText`/`setEditorComponent` wire into `EditorProps` additions defined in Task 8c-2.
- Phase 9 Task 6 `setTitle` wires into the `ChatViewProps.onSetTitle` prop established in Phase 8a Task 3.
- Phase 10 `todo-write` extension uses `addAutocompleteProvider` (Task 8c-4) for its checklist item completions.

---

## File Map

**New files:**
- `src/ui/EditorAutocomplete.tsx` — stacked autocomplete provider architecture (Task 4)
- `src/ui/autocomplete-registry.ts` — `addAutocompleteProvider` extension hook (Task 4)
- `tests/editor-prefix.test.ts` — `!command`/`!!command` prefix unit tests (Task 2)
- `tests/editor-at-file.test.ts` — `@filename` fuzzy search unit tests (Task 3)
- `tests/editor-autocomplete.test.ts` — autocomplete provider unit tests (Task 4)
- `tests/theme-switching.test.ts` — theme switching unit tests (Task 5)
- `tests/e2e/editor-journeys.spec.ts` — Playwright Editor journey tests (Task 6)
- `tests/e2e/theme-switching.spec.ts` — Playwright theme switch journey (Task 5)
- `tests/e2e/phase-8-full-journey.spec.ts` — combined ChatView journey (Task 7)

**Modified files:**
- `src/ui/Editor.tsx` — add `!`/`!!` prefix detection, `@file` autocomplete, image paste, border-colour-from-thinking-level (Tasks 2, 3)
- `src/ui/EditorProps` interface (in `Editor.tsx`) — add `thinkingLevel`, `onEditorReady` props (Task 2)
- `src/ui/ThemeProvider.tsx` — add `ThemeName` switcher, expose `useTheme` hook (Task 5)
- `src/ui/ChatView.tsx` — wire `!`/`!!` prefix to bash RPC, wire `@file` provider, wire `addAutocompleteProvider` (Tasks 2, 3, 4); pass `thinkingLevel` to `Editor` (Task 2)
- `src/ui/SettingsView.tsx` — add theme picker (Task 5)

---

## Task 1: `!command` and `!!command` Prefix Handling

**Files:**
- Create: `tests/editor-prefix.test.ts`
- Modify: `src/ui/Editor.tsx` — detect `!` prefix; expose prefix type to parent
- Modify: `src/ui/ChatView.tsx` — route `!command` → `client.sendBash()`; `!!command` → same but suppress from model history

**Goal:** `!cmd` runs bash and appends `BashExecutionBlock` to the message list. `!!cmd` runs bash but the command is hidden from the model (not added to the LLM context).

Design spec reference: `docs/superpowers/specs/2026-05-16-pidroid-design.md` §5.1 `Editor`, `BashExecutionBlock`.
UX spec reference: `docs/ux/phase-8-chatview-design.md` §8 mobile affordances.

Note: `ChatView.tsx` already has a `run_bash` case in `onSend` via `slash-command-router.ts`. The `!command` prefix is distinct — it should route through `Editor` without going through the slash-command router. Implement as a `prefixKind: "bash" | "bash-hidden" | "none"` detection in `Editor`'s `submit()` before the `onSend` call, then call a new `onBashSend(command, hidden)` prop.

- [ ] **Step 1: Write the failing tests**

Create `tests/editor-prefix.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { parseBashPrefix } from "../src/ui/Editor";

describe("parseBashPrefix", () => {
  it("detects ! prefix", () => {
    expect(parseBashPrefix("!ls -la")).toEqual({ kind: "bash", command: "ls -la" });
  });

  it("detects !! prefix", () => {
    expect(parseBashPrefix("!!cat secrets")).toEqual({ kind: "bash-hidden", command: "cat secrets" });
  });

  it("returns none for plain text", () => {
    expect(parseBashPrefix("hello world")).toEqual({ kind: "none" });
  });

  it("returns none for slash commands", () => {
    expect(parseBashPrefix("/clear")).toEqual({ kind: "none" });
  });

  it("handles just ! with no command as none", () => {
    expect(parseBashPrefix("!")).toEqual({ kind: "none" });
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```
npx vitest run tests/editor-prefix.test.ts
```
Expected: FAIL — `parseBashPrefix` not exported.

- [ ] **Step 3: Export `parseBashPrefix` from `Editor.tsx`**

Add to `src/ui/Editor.tsx` (as an exported pure function, not inside the component):
```typescript
export type BashPrefixResult =
  | { kind: "bash"; command: string }
  | { kind: "bash-hidden"; command: string }
  | { kind: "none" };

export function parseBashPrefix(text: string): BashPrefixResult {
  if (text.startsWith("!!") && text.slice(2).trim()) {
    return { kind: "bash-hidden", command: text.slice(2).trim() };
  }
  if (text.startsWith("!") && text.slice(1).trim()) {
    return { kind: "bash", command: text.slice(1).trim() };
  }
  return { kind: "none" };
}
```

- [ ] **Step 4: Run test to verify it passes**

```
npx vitest run tests/editor-prefix.test.ts
```
Expected: PASS.

- [ ] **Step 5: Add `onBashSend` prop to `EditorProps`**

```typescript
export interface EditorProps {
  onSend: (text: string) => void | Promise<void>;
  onBashSend?: (command: string, hidden: boolean) => void | Promise<void>;
  disabled: boolean;
  slashCommands?: SlashCommand[];
  thinkingLevel?: ThinkingLevel;  // controls border colour
  editorText?: string;            // controlled value override from extensions (Phase 9)
  onEditorReady?: (api: EditorApi) => void;  // Phase 9 setEditorComponent hook
}

export interface EditorApi {
  setText: (text: string) => void;
  clearText: () => void;
}
```

In `Editor`'s `submit()`, call `parseBashPrefix(value)` before `onSend`. If `kind !== "none"`, call `onBashSend(command, kind === "bash-hidden")` and clear the input. Otherwise call `onSend`.

- [ ] **Step 6: Add thinking-level border colour**

When `thinkingLevel` prop is provided, apply `borderColor: "var(--thinking-{level})"` to the textarea container. Default: `var(--thinking-off)`.

```typescript
const borderColor = thinkingLevel
  ? `var(--thinking-${thinkingLevel})`
  : "var(--thinking-off)";
```

- [ ] **Step 7: Wire `onBashSend` into `ChatView.tsx`**

In `ChatView.tsx`, add `onBashSend` handler:
- Push a `bash_exec` ChatEntry with `streaming: true`.
- Call `client.sendBash(command)`.
- Update the entry with stdout/stderr/exitCode on completion.
- If `hidden: true`, do not push a user message for the command.

Pass `thinkingLevel={thinkingLevel}` prop to `<Editor>`.

- [ ] **Step 8: Run tests**

```
npx vitest run tests/editor-prefix.test.ts && npm test
```
Expected: all PASS.

- [ ] **Step 9: Commit**

```bash
git add src/ui/Editor.tsx tests/editor-prefix.test.ts src/ui/ChatView.tsx
git commit -m "feat(editor): !cmd/!!cmd bash prefix, thinking-level border colour, EditorApi interface"
```

---

## Task 2: `@filename` Fuzzy File Search

**Files:**
- Create: `tests/editor-at-file.test.ts`
- Modify: `src/ui/Editor.tsx` — `@` trigger → fuzzy file search autocomplete dropdown

**Goal:** When the user types `@` followed by characters, show a file-search autocomplete dropdown. Selecting an entry inserts the file path.

Design spec reference: §5.1 `Editor` — `@filename fuzzy file search`.

- [ ] **Step 1: Write the failing tests**

Create `tests/editor-at-file.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { parseAtFileTrigger } from "../src/ui/Editor";

describe("parseAtFileTrigger", () => {
  it("detects @ trigger with query", () => {
    expect(parseAtFileTrigger("hello @foo")).toEqual({ triggered: true, query: "foo" });
  });

  it("detects @ at start", () => {
    expect(parseAtFileTrigger("@src/ui")).toEqual({ triggered: true, query: "src/ui" });
  });

  it("not triggered without @", () => {
    expect(parseAtFileTrigger("hello world")).toEqual({ triggered: false });
  });

  it("not triggered when @ has no characters after", () => {
    expect(parseAtFileTrigger("hello @")).toEqual({ triggered: false });
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```
npx vitest run tests/editor-at-file.test.ts
```

- [ ] **Step 3: Export `parseAtFileTrigger` and implement `@` autocomplete**

Add to `Editor.tsx`:
```typescript
export type AtFileTriggerResult =
  | { triggered: true; query: string }
  | { triggered: false };

export function parseAtFileTrigger(text: string): AtFileTriggerResult {
  // Match the last @ in the text followed by non-whitespace chars
  const match = text.match(/@(\S+)$/);
  if (match && match[1].length > 0) {
    return { triggered: true, query: match[1] };
  }
  return { triggered: false };
}
```

For the UI behaviour: Add `atFileResults?: string[]` and `onAtFileSearch?: (query: string) => void` to `EditorProps`. The dropdown for `@` uses the same `SlashCommandDropdown` pattern: show `atFileResults` when triggered, selecting one replaces the `@query` portion of the value.

`ChatView.tsx` passes `onAtFileSearch` which calls `client.send({ type: "bash", command: `find . -name "*${query}*" -maxdepth 5` })` and maps stdout lines into `setAtFileResults`. (A simple heuristic — full fuzzy search via the agent's `find` tool. Phase 9 can improve this.)

- [ ] **Step 4: Run tests**

```
npx vitest run tests/editor-at-file.test.ts && npm test
```

- [ ] **Step 5: Commit**

```bash
git add src/ui/Editor.tsx tests/editor-at-file.test.ts src/ui/ChatView.tsx
git commit -m "feat(editor): @filename fuzzy file search autocomplete"
```

---

## Task 3: Image Paste

**Files:**
- Modify: `src/ui/Editor.tsx` — handle `paste` event; extract image data; show preview
- Modify: `src/ui/ChatView.tsx` — `onImagePaste` handler embeds image as base64 data URL in message

**Goal:** Pasting an image from clipboard shows a thumbnail preview in the editor area. On send, the message includes an inline image attachment.

Design spec reference: §5.1 `Editor` — `Image paste`.

Note: There are no unit tests for paste events (DOM clipboard APIs are not testable in node env). The E2E test in Task 6 covers this.

- [ ] **Step 1: Add `onImagePaste` prop to `EditorProps`**

```typescript
export interface EditorProps {
  // ... existing ...
  onImagePaste?: (dataUrl: string) => void;
}
```

- [ ] **Step 2: Implement paste handler in `Editor.tsx`**

```typescript
const onPaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
  const items = Array.from(e.clipboardData.items);
  const imageItem = items.find((i) => i.type.startsWith("image/"));
  if (!imageItem) return;
  const file = imageItem.getAsFile();
  if (!file) return;
  e.preventDefault();
  const reader = new FileReader();
  reader.onload = () => {
    const dataUrl = reader.result as string;
    setPastedImage(dataUrl);
    onImagePaste?.(dataUrl);
  };
  reader.readAsDataURL(file);
};
```

Add `pastedImage` state; show a thumbnail `<img>` when set; clear on send.

- [ ] **Step 3: Wire in `ChatView.tsx`**

`onImagePaste` handler: store the data URL and on the next `onSend`, append an `image` ChatEntry with `{ kind: "image", src: dataUrl }`. Then include the image in the Pi RPC `prompt` message (check if pi-coding-agent's `prompt` command accepts image attachments; if it does, pass as `attachments: [{ type: "image", data: dataUrl }]`; if not, just display it in the ChatEntry without sending to the agent — note this in a TODO comment).

- [ ] **Step 4: Commit (no unit test — covered in E2E Task 6)**

```bash
git add src/ui/Editor.tsx src/ui/ChatView.tsx
git commit -m "feat(editor): image paste — thumbnail preview, send as inline attachment"
```

---

## Task 4: EditorAutocomplete — Extension Provider Hook

**Files:**
- Create: `src/ui/autocomplete-registry.ts`
- Create: `src/ui/EditorAutocomplete.tsx`
- Create: `tests/editor-autocomplete.test.ts`
- Modify: `src/ui/Editor.tsx` — call registered providers when slash filter active

**Goal:** Extensions register autocomplete providers via `addAutocompleteProvider`. The editor queries all registered providers and merges results into the slash dropdown.

Design spec reference: §5.1 `EditorAutocomplete` — `extensions can stack providers via addAutocompleteProvider`.

- [ ] **Step 1: Create `src/ui/autocomplete-registry.ts`**

```typescript
export interface AutocompleteProvider {
  name: string;
  /** Called when the editor input matches the provider's trigger. */
  getSuggestions: (query: string) => Promise<AutocompleteSuggestion[]> | AutocompleteSuggestion[];
  /** Return true if this provider should fire for the current input text. */
  matches: (text: string) => boolean;
}

export interface AutocompleteSuggestion {
  label: string;
  insertText: string;
  description?: string;
}

const providers: AutocompleteProvider[] = [];

export function addAutocompleteProvider(provider: AutocompleteProvider): void {
  providers.push(provider);
}

export function removeAutocompleteProvider(name: string): void {
  const idx = providers.findIndex((p) => p.name === name);
  if (idx !== -1) providers.splice(idx, 1);
}

export async function getSuggestionsFromAllProviders(text: string): Promise<AutocompleteSuggestion[]> {
  const active = providers.filter((p) => p.matches(text));
  const results = await Promise.all(active.map((p) => p.getSuggestions(text)));
  return results.flat();
}
```

- [ ] **Step 2: Write the failing tests**

Create `tests/editor-autocomplete.test.ts`:
```typescript
import { describe, it, expect, beforeEach } from "vitest";
import {
  addAutocompleteProvider,
  removeAutocompleteProvider,
  getSuggestionsFromAllProviders,
} from "../src/ui/autocomplete-registry";

describe("autocomplete-registry", () => {
  beforeEach(() => {
    removeAutocompleteProvider("test");
  });

  it("returns suggestions from a registered provider", async () => {
    addAutocompleteProvider({
      name: "test",
      matches: (text) => text.startsWith("/t"),
      getSuggestions: () => [{ label: "/todo", insertText: "/todo " }],
    });
    const results = await getSuggestionsFromAllProviders("/to");
    expect(results.some((r) => r.label === "/todo")).toBe(true);
  });

  it("does not call provider when input doesn't match", async () => {
    addAutocompleteProvider({
      name: "test",
      matches: (text) => text.startsWith("/x"),
      getSuggestions: () => [{ label: "/xyz", insertText: "/xyz " }],
    });
    const results = await getSuggestionsFromAllProviders("/to");
    expect(results).toHaveLength(0);
  });

  it("merges results from multiple providers", async () => {
    addAutocompleteProvider({
      name: "test",
      matches: () => true,
      getSuggestions: () => [{ label: "/a", insertText: "/a " }],
    });
    addAutocompleteProvider({
      name: "test2",
      matches: () => true,
      getSuggestions: () => [{ label: "/b", insertText: "/b " }],
    });
    const results = await getSuggestionsFromAllProviders("/");
    expect(results.some((r) => r.label === "/a")).toBe(true);
    expect(results.some((r) => r.label === "/b")).toBe(true);
    removeAutocompleteProvider("test2");
  });
});
```

- [ ] **Step 3: Run test to verify it fails**

```
npx vitest run tests/editor-autocomplete.test.ts
```

- [ ] **Step 4: Run test to verify it passes (implementation already written)**

The registry module is complete in Step 1. Run to confirm:
```
npx vitest run tests/editor-autocomplete.test.ts
```
Expected: PASS.

- [ ] **Step 5: Wire `getSuggestionsFromAllProviders` into `Editor.tsx`**

In the slash-filter path, after computing `filteredCommands` from `slashCommands` prop, also call `getSuggestionsFromAllProviders(slashFilter)` and merge results. Show merged results in the dropdown. Use `useEffect` with debounce (150ms) to avoid rapid async calls.

- [ ] **Step 6: Run all tests**

```
npm test
```
Expected: all PASS.

- [ ] **Step 7: Commit**

```bash
git add src/ui/autocomplete-registry.ts src/ui/EditorAutocomplete.tsx tests/editor-autocomplete.test.ts src/ui/Editor.tsx
git commit -m "feat(editor): EditorAutocomplete — stacked extension autocomplete providers"
```

---

## Task 5: Theme Switching UX

**Files:**
- Create: `tests/theme-switching.test.ts`
- Create: `tests/e2e/theme-switching.spec.ts`
- Modify: `src/ui/ThemeProvider.tsx` — add `useTheme` hook + `ThemeName` switcher
- Modify: `src/ui/SettingsView.tsx` — add theme picker UI

**Goal:** Users can switch between `dark` (default) and `light` (placeholder, same tokens for now — visual differentiation is a v2 polish item) from Settings. Theme persists via `OPFSSettingsStorage`.

Design spec reference: §5.1 `ThemeProvider` — "Hot-swappable on /reload".
UX spec reference: `docs/ux/phase-8-chatview-design.md` §1 (token system).

Note: Phase 8 delivers the switching infrastructure. A real "light" colour palette can follow in a polish pass. For now, define `light` as the same token values as `dark` — the architecture is in place.

- [ ] **Step 1: Write the failing tests**

Create `tests/theme-switching.test.ts`:
```typescript
import { describe, it, expect } from "vitest";
import { render, screen, fireEvent, act } from "@testing-library/react";
import { ThemeProvider, useTheme } from "../src/ui/ThemeProvider";

function ThemeConsumer() {
  const { theme, setTheme } = useTheme();
  return (
    <div>
      <span data-testid="theme">{theme}</span>
      <button onClick={() => setTheme("light")}>switch</button>
    </div>
  );
}

describe("ThemeProvider", () => {
  it("provides default dark theme", () => {
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    expect(screen.getByTestId("theme").textContent).toBe("dark");
  });

  it("switches theme when setTheme is called", async () => {
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    await act(async () => {
      fireEvent.click(screen.getByText("switch"));
    });
    expect(screen.getByTestId("theme").textContent).toBe("light");
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

```
npx vitest run tests/theme-switching.test.ts
```

- [ ] **Step 3: Update `ThemeProvider.tsx`**

```typescript
import { createContext, useContext, useState, type ReactNode } from "react";
import "./theme.css";

export type ThemeName = "dark" | "light";

interface ThemeContextValue {
  theme: ThemeName;
  setTheme: (name: ThemeName) => void;
}

const ThemeContext = createContext<ThemeContextValue>({ theme: "dark", setTheme: () => {} });

export function useTheme(): ThemeContextValue {
  return useContext(ThemeContext);
}

interface ThemeProviderProps {
  children: ReactNode;
  initialTheme?: ThemeName;
}

export function ThemeProvider({ children, initialTheme = "dark" }: ThemeProviderProps) {
  const [theme, setTheme] = useState<ThemeName>(initialTheme);

  // Apply theme class to document element for future light theme CSS overrides.
  // Currently "dark" is the only real theme; "light" class can override :root tokens.
  if (typeof document !== "undefined") {
    document.documentElement.setAttribute("data-theme", theme);
  }

  return (
    <ThemeContext.Provider value={{ theme, setTheme }}>
      {children}
    </ThemeContext.Provider>
  );
}
```

- [ ] **Step 4: Add theme picker to `SettingsView.tsx`**

In `src/ui/SettingsView.tsx`, import `useTheme` and add a theme-picker row:
```typescript
const { theme, setTheme } = useTheme();
// ...in JSX:
<div>
  <label>Theme</label>
  <select value={theme} onChange={(e) => setTheme(e.target.value as ThemeName)}>
    <option value="dark">Dark</option>
    <option value="light">Light</option>
  </select>
</div>
```

- [ ] **Step 5: Create E2E test**

Create `tests/e2e/theme-switching.spec.ts`:
```typescript
import { test, expect } from "@playwright/test";

test("theme picker is present in settings", async ({ page }) => {
  await page.goto("/");
  // Navigate to settings (adjust selector to match actual tab/button)
  await page.getByRole("tab", { name: /settings/i }).click();
  const themePicker = page.locator("select").filter({ hasText: /dark|light/i });
  await expect(themePicker).toBeVisible();
});
```

- [ ] **Step 6: Run tests**

```
npx vitest run tests/theme-switching.test.ts && npm run test:e2e -- --grep "theme picker"
```
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add src/ui/ThemeProvider.tsx tests/theme-switching.test.ts tests/e2e/theme-switching.spec.ts src/ui/SettingsView.tsx
git commit -m "feat(ui): theme switching — useTheme hook, Settings picker, dark/light infrastructure"
```

---

## Task 6: Editor E2E Journey Tests

**Files:**
- Create: `tests/e2e/editor-journeys.spec.ts`

**Goal:** Playwright coverage for the key Editor behaviours added in Tasks 1–4.

- [ ] **Step 1: Write E2E tests**

Create `tests/e2e/editor-journeys.spec.ts`:
```typescript
import { test, expect } from "@playwright/test";

test.describe("Editor journeys", () => {
  test("slash command autocomplete shows and selects", async ({ page }) => {
    await page.goto("/");
    const textarea = page.locator("textarea");
    await textarea.fill("/c");
    await expect(page.locator("[role=listbox]")).toBeVisible({ timeout: 2000 });
    await page.keyboard.press("Enter");
    // Textarea has the selected command inserted
    const val = await textarea.inputValue();
    expect(val).toMatch(/^\/\w/);
  });

  test("! prefix runs bash and shows BashExecutionBlock", async ({ page }) => {
    await page.goto("/");
    await page.locator("textarea").fill("!echo hello");
    await page.locator("textarea").press("Enter");
    const block = page.locator(".msg-bash-exec");
    await expect(block).toBeVisible({ timeout: 5000 });
    await expect(block).toContainText("echo hello");
  });

  test("!! prefix runs bash without user message", async ({ page }) => {
    await page.goto("/");
    await page.locator("textarea").fill("!!echo hidden");
    await page.locator("textarea").press("Enter");
    // No user message bubble — hidden from model
    const userMsgs = page.locator(".msg-user");
    await expect(userMsgs).toHaveCount(0, { timeout: 3000 });
    // But bash block appears
    await expect(page.locator(".msg-bash-exec")).toBeVisible({ timeout: 5000 });
  });

  test("multi-line input with Shift+Enter", async ({ page }) => {
    await page.goto("/");
    const textarea = page.locator("textarea");
    await textarea.fill("line1");
    await textarea.press("Shift+Enter");
    await textarea.type("line2");
    const val = await textarea.inputValue();
    expect(val).toContain("\n");
    // Does not submit on Shift+Enter
    await expect(page.locator(".msg-user")).toHaveCount(0);
  });
});
```

- [ ] **Step 2: Run E2E tests**

```
npm run test:e2e -- --grep "Editor journeys"
```
Expected: all PASS.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/editor-journeys.spec.ts
git commit -m "test(e2e): Editor journey tests — slash autocomplete, !cmd, !!cmd, multi-line"
```

---

## Task 7: Full Phase 8 Journey E2E + UX Review

**Files:**
- Create: `tests/e2e/phase-8-full-journey.spec.ts`

**Goal:** Combined ChatView journey from cold launch through multiple interaction types, verifying the full Phase 8 surface hangs together. Final UX review checkpoint.

- [ ] **Step 1: Write the full journey E2E test**

Create `tests/e2e/phase-8-full-journey.spec.ts`:
```typescript
import { test, expect } from "@playwright/test";

test("full Phase 8 ChatView journey", async ({ page }) => {
  await page.goto("/");

  // 1. Layout present
  await expect(page.locator(".chat-header")).toBeVisible();
  await expect(page.locator(".chat-footer")).toBeVisible();
  await expect(page.locator(".working-indicator")).not.toBeVisible();

  // 2. Send user message
  await page.locator("textarea").fill("write a hello world function in TypeScript");
  await page.locator("textarea").press("Enter");

  // 3. User message renders
  await expect(page.locator(".msg-user").first()).toBeVisible();

  // 4. Working indicator appears during stream
  await expect(page.locator(".working-indicator")).toBeVisible({ timeout: 3000 });

  // 5. Assistant response streams in
  await expect(page.locator(".msg-assistant").first()).toBeVisible({ timeout: 5000 });

  // 6. Stream completes (no cursor)
  await expect(page.locator(".streaming-cursor")).not.toBeVisible({ timeout: 10000 });

  // 7. Working indicator gone
  await expect(page.locator(".working-indicator")).not.toBeVisible();

  // 8. Footer shows some stats (token count should be non-zero after a turn)
  const footer = page.locator(".chat-footer");
  await expect(footer).toContainText(/%/, { timeout: 5000 });
});
```

- [ ] **Step 2: Run the full journey test**

```
npm run test:e2e -- --grep "full Phase 8 ChatView journey"
```
Expected: PASS.

- [ ] **Step 3: Full UX review against design doc**

Cross-check every section of `docs/ux/phase-8-chatview-design.md`:
- [ ] §2 Layout: Header at top, Footer at bottom, correct order of components
- [ ] §3 Tokens: dark background, correct foreground colours
- [ ] §4 Header: 44px, session name truncates, model and thinking badges present
- [ ] §5 Footer: 3 lines, context% colour coded, monospace
- [ ] §6 WorkingIndicator: Unicode spinner animates, hidden when not streaming
- [ ] §7 WidgetSlot: zero-height when no widgets
- [ ] §8 Mobile affordances: no unwanted text selection highlight on tap, Shift+Enter for newline
- [ ] §9 Open questions resolved: Footer truncation behaviour documented; Header model badge reserved for Phase 8c v2 tap

- [ ] **Step 4: Run full test suite**

```
npm test && npm run test:e2e
```
Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add tests/e2e/phase-8-full-journey.spec.ts
git commit -m "test(e2e): Phase 8 full ChatView journey + UX review pass"
```

---

## Summary

Phase 8c delivers 7 tasks completing the full Phase 8 ChatView surface.

**Estimated effort:** 3–4 days for an engineer familiar with React.

**Total Phase 8 estimated effort (8a + 8b + 8c):** 9–12 working days.

**Interfaces produced for Phase 9:**
- `EditorProps.editorText` — `setEditorText` wires into this (Phase 9 Task 7).
- `EditorProps.onEditorReady` / `EditorApi` — `setEditorComponent` wires into this (Phase 9 Task 7).
- `ChatViewProps.onSetTitle`, `onSetWorkingMessage`, `onSetFooterEntries`, `onSetWidgets` — established in Phase 8a; Phase 9 Tasks 5–7 wire these.

**Interfaces produced for Phase 10:**
- `addAutocompleteProvider(provider)` — `todo-write` extension may register an autocomplete provider for its checklist items.
- `registerMessageRenderer(type, renderer)` (from Phase 8b) — `todo-write` uses this for its live checklist view.
