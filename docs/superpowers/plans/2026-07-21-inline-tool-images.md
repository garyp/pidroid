# Inline Tool-Returned Images Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Render images returned by tools inline inside their tool card in the PiDroid transcript, reusing the existing `InlineImage` component, on both the live event path and the session-history/resume path.

**Architecture:** Pure UI change. The Explore trace confirmed the worker already forwards the full tool result (`tool_execution_end.result?: unknown`, structured-cloned) with its `content` array (text + image parts) intact — the drop happens client-side in `ChatView.tsx`, which extracts only `type:"text"`. We add image extractors (shared module), carry images on the `tool_call` ChatEntry, and render them via `InlineImage` (expand-gated) in `ToolCallBlock`. Both the live `tool_execution_end` handler and the `messagesFromHistory` resume path are wired so images survive a reload/worker restart. A seam-gated test-only `test_image` tool provides a deterministic image-returning tool for E2E/Android.

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`), React 19, Vitest + jsdom + `@testing-library/react`, Playwright, Android emulator vitest suite.

**Spec:** `docs/superpowers/specs/2026-07-20-inline-tool-images.md`

## Global Constraints

- **No `pi-rpc-server.ts` / `pi-rpc/types.ts` wire change.** The trace confirmed the wire already carries image parts as `result?: unknown`. Do NOT add a wire field. (Spec risk #1 resolved: this is a client-only projection change.)
- **Reuse `InlineImage`** (`src/ui/renderers/InlineImage.tsx`) for the `<img>`; keep its scheme allowlist. Build `src` as `` `data:${mimeType};base64,${data}` `` (passes the `data:` allowlist).
- **Cover BOTH paths:** live (`tool_execution_end`) AND history (`messagesFromHistory`) — a missing history path is a resume/re-apply gap (an AGENTS.md "bug shape").
- **Expand-gated rendering:** images render only when the tool card is expanded (inside the existing `{!collapsed && …}` body) — avoids decoding cost on long collapsed transcripts.
- **The `test_image` tool is test-only:** registered in `worker.ts` gated on `import.meta.env.PIDROID_TEST_SEAM === "1"`. Production builds (seam unset) must not register it. This is the ONLY `src/agent/**` change; it is test-infra, not runtime behavior, but it does mean an Android run is warranted (Task 6). The feature code itself is renderer-only.
- **TS strict / `verbatimModuleSyntax` / `noUnusedLocals` / `noUnusedParameters`** — `import type` for type-only symbols; no unused imports/params.
- **Branch:** develop on `claude/inline-tool-images` (already created off `origin/main`); commit directly after each task's tests pass.
- **Test commands:** `npx vitest run tests/<file>` (single), `npm test` (full unit), `npm run build` (typecheck: `tsc --noEmit`), `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npx playwright test tests/e2e/<file>` (Playwright in sandbox), `npm run test:android` / targeted android spec.

---

## Task 1: `tool-result-images.ts` — image extractors

Two pure extractors: one for the live tool result shape (`result.content`), one for the persisted history shape (`content` may be a string or an array). Shared type.

**Files:**
- Create: `src/ui/tool-result-images.ts`
- Test: `tests/tool-result-images.test.ts`

**Interfaces:**
- Produces:
  - `interface ToolResultImage { data: string; mimeType: string }`
  - `function extractToolResultImages(result: unknown): ToolResultImage[] | undefined` — reads `result.content` (array of `{type,...}`), returns the `type:"image"` parts (with string `data`+`mimeType`), or `undefined` if none.
  - `function extractHistoryImages(content: unknown): ToolResultImage[] | undefined` — reads a persisted `toolResult` message `content` (string → no images; array → the `type:"image"` parts), or `undefined` if none.

- [ ] **Step 1: Write the failing test**

Create `tests/tool-result-images.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { extractToolResultImages, extractHistoryImages } from "../src/ui/tool-result-images";

describe("extractToolResultImages (live result shape)", () => {
  it("returns image parts from result.content", () => {
    const result = {
      content: [
        { type: "text", text: "here is your chart" },
        { type: "image", data: "AAAA", mimeType: "image/png" },
      ],
    };
    expect(extractToolResultImages(result)).toEqual([{ data: "AAAA", mimeType: "image/png" }]);
  });

  it("returns undefined when there are no image parts", () => {
    expect(extractToolResultImages({ content: [{ type: "text", text: "x" }] })).toBeUndefined();
  });

  it("returns undefined for non-object / missing content", () => {
    expect(extractToolResultImages(undefined)).toBeUndefined();
    expect(extractToolResultImages("nope")).toBeUndefined();
    expect(extractToolResultImages({})).toBeUndefined();
  });

  it("skips malformed image parts (missing data/mimeType)", () => {
    const result = {
      content: [
        { type: "image", data: "ok", mimeType: "image/png" },
        { type: "image", data: 123, mimeType: "image/png" },
        { type: "image", data: "nomime" },
      ],
    };
    expect(extractToolResultImages(result)).toEqual([{ data: "ok", mimeType: "image/png" }]);
  });

  it("returns multiple images preserving order", () => {
    const result = {
      content: [
        { type: "image", data: "one", mimeType: "image/png" },
        { type: "text", text: "between" },
        { type: "image", data: "two", mimeType: "image/jpeg" },
      ],
    };
    expect(extractToolResultImages(result)).toEqual([
      { data: "one", mimeType: "image/png" },
      { data: "two", mimeType: "image/jpeg" },
    ]);
  });
});

describe("extractHistoryImages (persisted toolResult content)", () => {
  it("returns image parts from an array content", () => {
    const content = [
      { type: "text", text: "note" },
      { type: "image", data: "BBBB", mimeType: "image/png" },
    ];
    expect(extractHistoryImages(content)).toEqual([{ data: "BBBB", mimeType: "image/png" }]);
  });

  it("returns undefined for a plain string content (text-only result)", () => {
    expect(extractHistoryImages("just text")).toBeUndefined();
  });

  it("returns undefined when array has no image parts", () => {
    expect(extractHistoryImages([{ type: "text", text: "x" }])).toBeUndefined();
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/tool-result-images.test.ts`
Expected: FAIL (module does not exist).

- [ ] **Step 3: Write the implementation**

Create `src/ui/tool-result-images.ts`:

```ts
/**
 * Extract image content parts from a tool result, for inline rendering in the
 * tool card. Two entry points because the same logical data arrives in two
 * shapes: the LIVE `tool_execution_end.result` (an AgentToolResult whose
 * `content` is `Array<TextContent | ImageContent>`), and the PERSISTED history
 * `toolResult` message `content` (which may be a plain string for text-only
 * results, or the same array). Keeping both here keeps the two call sites in
 * ChatView.tsx DRY and independently testable.
 */

export interface ToolResultImage {
  data: string;
  mimeType: string;
}

function imagePartsFromArray(content: unknown[]): ToolResultImage[] | undefined {
  const images: ToolResultImage[] = [];
  for (const part of content) {
    if (typeof part !== "object" || part === null) continue;
    const p = part as Record<string, unknown>;
    if (p["type"] !== "image") continue;
    if (typeof p["data"] === "string" && typeof p["mimeType"] === "string") {
      images.push({ data: p["data"], mimeType: p["mimeType"] });
    }
  }
  return images.length > 0 ? images : undefined;
}

/** Live tool result: `result.content` is an array of content parts. */
export function extractToolResultImages(result: unknown): ToolResultImage[] | undefined {
  if (!result || typeof result !== "object") return undefined;
  const content = (result as { content?: unknown }).content;
  if (!Array.isArray(content)) return undefined;
  return imagePartsFromArray(content);
}

/** Persisted history toolResult content: a string (text-only) or a parts array. */
export function extractHistoryImages(content: unknown): ToolResultImage[] | undefined {
  if (!Array.isArray(content)) return undefined;
  return imagePartsFromArray(content);
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `npx vitest run tests/tool-result-images.test.ts`
Expected: PASS (all cases).

- [ ] **Step 5: Commit**

```bash
git add src/ui/tool-result-images.ts tests/tool-result-images.test.ts
git commit -m "feat(ui): tool-result image extractors (live + history shapes)"
```

---

## Task 2: Carry images on the `tool_call` entry + render in `ToolCallBlock`

Extend the entry type, thread it through `MessageList`'s dispatcher, and render images via `InlineImage` in the expanded tool card.

**Files:**
- Modify: `src/ui/MessageList.tsx` (`ChatEntry` `tool_call` variant + `renderEntry` dispatch)
- Modify: `src/ui/renderers/ToolCallBlock.tsx` (new `images?` prop + render)
- Test: `tests/renderers/tool-call-block.test.tsx` (extend), `tests/message-list.test.tsx` (extend)

**Interfaces:**
- Consumes: `ToolResultImage`, `InlineImage`.
- Produces: `tool_call` ChatEntry gains `images?: ToolResultImage[]`; `ToolCallBlock` gains `images?: ToolResultImage[]`.

- [ ] **Step 1: Write the failing tests**

Add to `tests/renderers/tool-call-block.test.tsx` (ensure imports include `render`, `screen`, `fireEvent` from `@testing-library/react`; the file is jsdom-env — keep its existing header):

```tsx
it("renders tool-result images via InlineImage when expanded", () => {
  render(
    <ToolCallBlock
      toolName="test_image"
      input="{}"
      output="done"
      status="ok"
      collapsed={false}
      onToggle={() => {}}
      images={[{ data: "AAAA", mimeType: "image/png" }]}
    />,
  );
  const img = document.querySelector(".msg-tool-call img") as HTMLImageElement | null;
  expect(img).not.toBeNull();
  expect(img!.getAttribute("src")).toBe("data:image/png;base64,AAAA");
});

it("does not render images when collapsed", () => {
  render(
    <ToolCallBlock
      toolName="test_image"
      input="{}"
      output="done"
      status="ok"
      collapsed={true}
      onToggle={() => {}}
      images={[{ data: "AAAA", mimeType: "image/png" }]}
    />,
  );
  expect(document.querySelector(".msg-tool-call img")).toBeNull();
});

it("renders an image-only result (no text output) when expanded", () => {
  render(
    <ToolCallBlock
      toolName="test_image"
      input="{}"
      status="ok"
      collapsed={false}
      onToggle={() => {}}
      images={[{ data: "BBBB", mimeType: "image/jpeg" }]}
    />,
  );
  const img = document.querySelector(".msg-tool-call img") as HTMLImageElement | null;
  expect(img).not.toBeNull();
  expect(img!.getAttribute("src")).toBe("data:image/jpeg;base64,BBBB");
});
```

Add to `tests/message-list.test.tsx` (match its existing imports/harness — it renders `MessageList` with an `entries` array):

```tsx
it("passes tool_call images through to the rendered tool card", () => {
  render(
    <MessageList
      entries={[
        {
          id: "t1",
          kind: "tool_call",
          toolName: "test_image",
          input: "{}",
          status: "ok",
          collapsed: false,
          images: [{ data: "CCCC", mimeType: "image/png" }],
        },
      ]}
    />,
  );
  const img = document.querySelector(".msg-tool-call img") as HTMLImageElement | null;
  expect(img?.getAttribute("src")).toBe("data:image/png;base64,CCCC");
});
```

- [ ] **Step 2: Run to verify they fail**

Run: `npx vitest run tests/renderers/tool-call-block.test.tsx tests/message-list.test.tsx`
Expected: FAIL (`images` prop not accepted; no `<img>` rendered).

- [ ] **Step 3: Extend the `ChatEntry` `tool_call` variant + dispatch (MessageList.tsx)**

In `src/ui/MessageList.tsx`, add the import at the top:

```ts
import type { ToolResultImage } from "./tool-result-images";
```

Change the `tool_call` variant of `ChatEntry` (add `images?`):

```ts
  | { id: string; kind: "tool_call"; toolName: string; input: string; output?: string; status: "pending" | "ok" | "error"; collapsed: boolean; renderCall?: string; renderResult?: string; stdout?: string; stderr?: string; returnValue?: string; streaming?: boolean; images?: ToolResultImage[] }
```

In `renderEntry`, the `case "tool_call":` returns `<ToolCallBlock … />` — add the `images` prop:

```tsx
          images={entry.images}
```

(Place it alongside the existing props, e.g. right after `streaming={entry.streaming}`.)

- [ ] **Step 4: Render images in `ToolCallBlock`**

In `src/ui/renderers/ToolCallBlock.tsx`:

Add imports:

```ts
import { InlineImage } from "./InlineImage";
import type { ToolResultImage } from "../tool-result-images";
```

Add `images?` to `ToolCallBlockProps`:

```ts
  /** Image content parts returned by the tool, rendered inline when expanded. */
  images?: ToolResultImage[];
```

Add `images` to the destructured params in the component signature (after `streaming,`):

```ts
  images,
```

Compute a flag near the other derived values (after `const structuredOutput = …`):

```ts
  const hasImages = images !== undefined && images.length > 0;
```

Change the output-area guard and prepend an images block. Replace the existing output block:

```tsx
          {(output !== undefined || renderResult !== undefined || structuredOutput !== null || hasImages) && (
            <div
              className="tool-output"
              style={{ marginTop: "4px", borderTop: "1px solid var(--border)", paddingTop: "4px" }}
            >
              {hasImages && (
                <div className="tool-output-images">
                  {images!.map((img, i) => (
                    <InlineImage
                      key={i}
                      src={`data:${img.mimeType};base64,${img.data}`}
                      alt={`${toolName} output image ${i + 1}`}
                    />
                  ))}
                </div>
              )}
              {renderResult !== undefined ? (
                renderResult
              ) : structuredOutput !== null ? (
                structuredOutput
              ) : output !== undefined ? (
                <TruncatedText text={output} language={outputLanguage} />
              ) : null}
            </div>
          )}
```

(The whole block already sits inside the `{!collapsed && ( … )}` body, so images are expand-gated automatically.)

- [ ] **Step 5: Run the tests + typecheck**

Run: `npx vitest run tests/renderers/tool-call-block.test.tsx tests/message-list.test.tsx`
Expected: PASS (new + existing).

Run: `npm run build`
Expected: 0 errors.

- [ ] **Step 6: Commit**

```bash
git add src/ui/MessageList.tsx src/ui/renderers/ToolCallBlock.tsx tests/renderers/tool-call-block.test.tsx tests/message-list.test.tsx
git commit -m "feat(ui): render tool-result images inline in the tool card (expand-gated)"
```

---

## Task 3: Wire extractors into ChatView (live + history paths)

Populate `images` on the `tool_call` entry from both the live `tool_execution_end` event and the persisted history `toolResult` message.

**Files:**
- Modify: `src/ui/ChatView.tsx`
- Test: `tests/messages-from-history.test.ts` (extend — covers the resume path)

**Interfaces:**
- Consumes: `extractToolResultImages`, `extractHistoryImages` (Task 1).

- [ ] **Step 1: Write the failing test (history/resume path)**

Add to `tests/messages-from-history.test.ts` (match its existing imports — it imports `messagesFromHistory` from `../src/ui/ChatView`):

```ts
it("attaches tool-result images to the tool_call entry on history replay", () => {
  const raw = [
    {
      role: "assistant",
      content: [{ type: "toolCall", id: "tc1", name: "test_image", arguments: {} }],
    },
    {
      role: "toolResult",
      toolCallId: "tc1",
      isError: false,
      content: [
        { type: "text", text: "rendered chart" },
        { type: "image", data: "AAAA", mimeType: "image/png" },
      ],
    },
  ];
  const entries = messagesFromHistory(raw);
  const tool = entries.find((e) => e.kind === "tool_call");
  expect(tool?.kind).toBe("tool_call");
  if (tool?.kind !== "tool_call") throw new Error("expected a tool_call entry");
  expect(tool.images).toEqual([{ data: "AAAA", mimeType: "image/png" }]);
  expect(tool.output).toBe("rendered chart");
  expect(tool.status).toBe("ok");
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/messages-from-history.test.ts`
Expected: FAIL (`tool.images` is `undefined` — history path doesn't extract images yet).

- [ ] **Step 3: Wire the history path (ChatView.tsx `messagesFromHistory`)**

Add the import near the top of `src/ui/ChatView.tsx` (with the other `./…` imports):

```ts
import { extractToolResultImages, extractHistoryImages } from "./tool-result-images";
```

In the `role === "toolResult"` branch, the line that updates the entry currently reads:

```ts
        entries[idx!] = { ...e, output: extractHistoryText(msg["content"]), status: isError ? "error" : "ok" };
```

Replace it with:

```ts
        const histImages = extractHistoryImages(msg["content"]);
        entries[idx!] = {
          ...e,
          output: extractHistoryText(msg["content"]),
          status: isError ? "error" : "ok",
          ...(histImages ? { images: histImages } : {}),
        };
```

- [ ] **Step 4: Wire the live path (ChatView.tsx `tool_execution_end` handler)**

In the `case "tool_execution_end":` handler, after `const outputText = extractToolResultText(event.result);`, add:

```ts
      const resultImages = extractToolResultImages(event.result);
```

Then in the `setMessages` mapper, add `images` to BOTH returned entry objects (the `details !== undefined` branch and the fallback branch), alongside the existing spread. In each `return { …m, status: newStatus, … }` object add:

```ts
                ...(resultImages ? { images: resultImages } : {}),
```

(Add it in both branches so images attach whether or not the javascript-tool `details` path is taken.)

- [ ] **Step 5: Run tests + full suite + typecheck**

Run: `npx vitest run tests/messages-from-history.test.ts`
Expected: PASS.

Run: `npm run build`
Expected: 0 errors.

Run: `npm test`
Expected: PASS (whole unit suite — confirms no ChatView regressions).

- [ ] **Step 6: Commit**

```bash
git add src/ui/ChatView.tsx tests/messages-from-history.test.ts
git commit -m "feat(ui): populate tool_call images from live event and history replay"
```

---

## Task 4: Seam-gated `test_image` tool (E2E/Android driver)

A deterministic image-returning tool, registered only under the test seam, so E2E/Android can drive a real tool result carrying an image via the mock-LLM `[MOCK_TOOL_USE:test_image:{}]` sentinel.

**Files:**
- Create: `src/extensions-default/test-image-tool.ts`
- Modify: `src/agent/worker.ts` (register the factory gated on `PIDROID_TEST_SEAM`)
- Test: none new here (its behavior is exercised by Tasks 5/6). Typecheck via `npm run build`.

**Interfaces:**
- Produces: `function testImageToolFactory(pi: ExtensionAPI): void` registering a `test_image` tool returning `content: [{type:"text"}, {type:"image", data, mimeType:"image/png"}]`.

- [ ] **Step 1: Write the tool factory**

Create `src/extensions-default/test-image-tool.ts`:

```ts
/**
 * TEST-ONLY tool. Registered only when PIDROID_TEST_SEAM === "1" (see
 * worker.ts). Returns a tiny 1x1 PNG as an image content part so E2E/Android
 * tests can drive the inline-tool-image rendering path deterministically via
 * the mock-LLM sentinel `[MOCK_TOOL_USE:test_image:{}]`. Never registered in
 * production builds.
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";

// 1x1 transparent PNG (base64), for a cheap, valid image payload.
const TINY_PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

export function testImageToolFactory(pi: ExtensionAPI): void {
  pi.registerTool({
    name: "test_image",
    label: "Test Image",
    description: "TEST ONLY: returns a tiny PNG image content part.",
    parameters: {
      type: "object" as const,
      properties: {},
      required: [] as const,
    },
    async execute(): Promise<AgentToolResult<null>> {
      return {
        content: [
          { type: "text", text: "here is a test image" },
          { type: "image", data: TINY_PNG_BASE64, mimeType: "image/png" },
        ],
        details: null,
      };
    },
  });
}
```

(If `npm run build` reports the `execute` signature needs the same positional params as `todo.ts`/`web-fetch.ts` — `(_toolCallId, _params, _signal?, _onUpdate?, _ctx?)` — match the arity the installed `ExtensionAPI.registerTool` type requires. Read `src/extensions-default/web-fetch.ts`'s `execute` signature and mirror it. The return value shape is unchanged.)

- [ ] **Step 2: Register it gated on the seam (worker.ts)**

In `src/agent/worker.ts`, add the import with the other extension-factory imports:

```ts
import { testImageToolFactory } from "../extensions-default/test-image-tool";
```

In the `new OPFSResourceLoader(undefined, extDeps, [ … ])` factory array (after `sample-slot-widget`), append the seam-gated entry:

```ts
    ...(import.meta.env.PIDROID_TEST_SEAM === "1"
      ? [{ name: "test-image", factory: testImageToolFactory as never }]
      : []),
```

- [ ] **Step 3: Typecheck**

Run: `npm run build`
Expected: 0 errors. (This is the only gate for this task; behavior is verified in Tasks 5/6.)

- [ ] **Step 4: Commit**

```bash
git add src/extensions-default/test-image-tool.ts src/agent/worker.ts
git commit -m "test(agent): seam-gated test_image tool for inline-image E2E/Android"
```

---

## Task 5: Playwright E2E — image renders in the tool card

**Files:**
- Test: `tests/e2e/inline-tool-images.spec.ts`

**Interfaces:**
- Consumes: the mock-LLM `[MOCK_TOOL_USE:<tool>:<inputJson>]` sentinel (see `src/stubs/llm-fetch-mock.ts`), the setup fixture, the seam-gated `test_image` tool (Task 4). PIDROID_MOCK_LLM + PIDROID_TEST_SEAM are set by the Playwright/E2E harness.

- [ ] **Step 1: Write the E2E spec**

Create `tests/e2e/inline-tool-images.spec.ts`:

```ts
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("inline tool images", () => {
  test("a tool-returned image renders inside the tool card, expand/collapse toggles it", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Drive the seam-gated test_image tool via the mock-LLM sentinel.
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_TOOL_USE:test_image:{}]");
    await page.getByRole("button", { name: "Send" }).click();

    // The tool card appears and reaches a terminal (ok) status.
    const toolCard = page.locator(".msg-tool-call").first();
    await expect(toolCard).toBeVisible({ timeout: 10_000 });
    await expect(toolCard.locator(".tool-status")).toHaveText(/ok/, { timeout: 10_000 });

    // Ensure the card is expanded (toggle button flips ▶/▼). If collapsed, expand.
    const toggle = toolCard.getByRole("button").first();
    const img = toolCard.locator("img");
    if ((await img.count()) === 0) {
      await toggle.click();
    }
    await expect(img).toHaveCount(1, { timeout: 5_000 });
    await expect(img).toHaveAttribute("src", /^data:image\/png;base64,/);

    // Collapse hides the image; expand shows it again.
    await toggle.click();
    await expect(toolCard.locator("img")).toHaveCount(0);
    await toggle.click();
    await expect(toolCard.locator("img")).toHaveCount(1);
  });
});
```

- [ ] **Step 2: Run it**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npx playwright test tests/e2e/inline-tool-images.spec.ts`
Expected: PASS. If the tool card renders expanded by default, the `if ((await img.count()) === 0)` guard is a no-op; if collapsed by default, it expands first. Adjust only the toggle/expect sequence (not feature code) if the default collapse state differs.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/inline-tool-images.spec.ts
git commit -m "test(e2e): tool-returned image renders in tool card with expand/collapse"
```

---

## Task 6: Android on-device verification

Confirm a base64 `data:` image from a tool result decodes and renders in the real Android WebView under PiDroid's CSP.

**Files:**
- Test: `tests/android/inline-tool-images.spec.ts`

**Interfaces:**
- Consumes: android emulator helpers (`listDevices`, `forceStopApp`, `clearAppData`, `clearLogcat`, `startApp`, `forwardWebViewCdp`, `waitFor`, `evaluateInTarget`) from `tests/android/helpers/emulator`; the seam-gated `test_image` tool (the Android vitest global setup sets PIDROID_MOCK_LLM + PIDROID_TEST_SEAM per AGENTS.md).

- [ ] **Step 1: Ensure an emulator is running**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
If empty: start one (`emulator -list-avds`, `emulator -avd <name> -no-snapshot-load &`, `adb wait-for-device`). If genuinely unavailable, REPORT BLOCKED — do not silently skip; commit the spec for a later run.

- [ ] **Step 2: Write the Android spec**

Create `tests/android/inline-tool-images.spec.ts`, reusing the `beforeAll` boot pattern from `tests/android/javascript.spec.ts` (force-stop, clear data, start app, forward CDP, wait for the tab bar). Then:

```ts
  it("renders a tool-returned image inline on-device", async () => {
    // Drive the seam-gated test_image tool via the mock-LLM sentinel.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(() => {
        const ta = document.querySelector('.editor textarea');
        const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set;
        setter.call(ta, '[MOCK_TOOL_USE:test_image:{}]');
        ta.dispatchEvent(new Event('input', { bubbles: true }));
        [...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Send').click();
        return 'sent';
      })()`,
    );

    // Wait for the tool card, expand if needed, then confirm the <img> decoded.
    const info = await waitFor(
      cdpPort,
      async (p) => {
        const json = (await evaluateInTarget(
          p,
          "page",
          `(() => {
            const card = document.querySelector('.msg-tool-call');
            if (!card) return JSON.stringify(null);
            let img = card.querySelector('img');
            if (!img) {
              const toggle = card.querySelector('button');
              if (toggle) toggle.click();
              img = card.querySelector('img');
            }
            if (!img) return JSON.stringify(null);
            return JSON.stringify({
              src: (img.getAttribute('src') || '').slice(0, 24),
              // naturalWidth > 0 proves the base64 data: URL actually decoded in the WebView.
              decoded: img.complete && img.naturalWidth > 0,
            });
          })()`,
        )) as string;
        const v = JSON.parse(json);
        return v ? v : undefined;
      },
      { timeoutMs: 20_000, label: "tool image render" },
    );
    expect(info.src).toBe("data:image/png;base64,");
    expect(info.decoded, "base64 data: image failed to decode in the Android WebView").toBe(true);
  }, 60_000);
```

(`img.complete && img.naturalWidth > 0` is the on-device proof the `data:` image decoded under CSP — the specific risk a unit/Playwright test can't catch.)

- [ ] **Step 3: Run the targeted Android spec**

Run: `npm run test:android:build && npm run test:android:install && npx vitest run --config vitest.android.config.ts tests/android/inline-tool-images.spec.ts`
Expected: PASS. If `decoded` is false, PiDroid's CSP is blocking `data:` images in this context (unlikely — user-pasted images already render via `data:`); investigate the CSP `img-src` directive. Respect the cycle budget; run at least once.

- [ ] **Step 4: Commit**

```bash
git add tests/android/inline-tool-images.spec.ts
git commit -m "test(android): on-device tool-returned image decodes and renders"
```

---

## Task 7: Green gate + push

- [ ] **Step 1: Full suite + typecheck**

Run: `npm run build` — Expected: 0 errors.
Run: `npm test` — Expected: PASS.

- [ ] **Step 2: Push the branch**

```bash
git push -u origin claude/inline-tool-images
```

Retry on network failure with exponential backoff (2s, 4s, 8s, 16s).

---

## Self-Review

**Spec coverage:**
- §3 "images render inside the tool card, reuse InlineImage" → Task 2 (`ToolCallBlock` → `InlineImage`). ✅
- §3 data-flow #1 "confirm wire carries image parts; extend projection if dropped" → resolved by the Explore trace: wire already carries them; the drop is client-side `extractToolResultText`. Fixed client-side in Tasks 1+3 — no wire change (documented in Global Constraints). ✅
- §3 data-flow #2 "render image parts via InlineImage as `data:<mime>;base64,<data>`, respect collapse/expand" → Task 2 (expand-gated inside `{!collapsed}`, data-URL construction). ✅
- §3 constraints: scheme allowlist kept (reuse InlineImage) ✅; column-width cap (InlineImage `maxWidth:100%`) ✅; expand-gated to avoid decode cost ✅.
- §4 Unit: extractors (Task 1), ToolCallBlock mapping + data-URL + scheme guard reuse (Task 2), history replay (Task 3). ✅
- §4 Playwright: Task 5 (img with `data:` src in the card + collapse/expand). ✅
- §4 Android: Task 6 (on-device decode under CSP). ✅
- §5 risk "wire projection — pure-UI or worker change?" → resolved to pure-UI (Global Constraints). The only `src/agent` change is the seam-gated test tool (Task 4), which is why Task 6 (Android) is retained. ✅
- §5 risk "payload size / perf on long transcripts" → expand-gated rendering. ✅
- §5 risk "CSP data: images" → Task 6 `naturalWidth>0` decode assertion (and user-paste already proves `data:` works). ✅
- Beyond-spec but required by AGENTS.md bug-shapes: the **resume/re-apply path** — images on history replay — is covered (Task 3 + its unit test), so a reloaded session keeps tool images. ✅ (Risk noted below.)

**Placeholder scan:** every code step carries full code; `chromium-1194` and the `execute`-arity note in Task 4 are concrete lookups, not placeholders.

**Type consistency:** `ToolResultImage { data; mimeType }` defined in Task 1, consumed identically by the `tool_call` entry + `ToolCallBlock` prop (Task 2), the ChatView call sites (Task 3), and the `test_image` tool's `content` image part (Task 4). `extractToolResultImages`/`extractHistoryImages` names match between Task 1 (produce), Task 3 (consume), and the tests. The data-URL string `` `data:${mimeType};base64,${data}` `` is identical in Task 2 (render), Task 5 (`/^data:image\/png;base64,/`), and Task 6 (`"data:image/png;base64,"`).

**Known risk to flag at final review (not a code gap):** whether pi-coding-agent's session serialization actually persists tool-result *image* content parts to the JSONL (vs. stripping them on save). `extractHistoryImages` correctly surfaces images when the saved `content` contains them; if upstream drops images at persist time, resumed sessions won't show tool images regardless of this code. The Android `session-resume` behavior and a follow-up check against the persisted session format would confirm. Out of scope to change upstream here.
