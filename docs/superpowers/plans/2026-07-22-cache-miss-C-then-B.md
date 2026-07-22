# Cache-Miss Extension: Generic Custom-Entry A2UI Rendering (C) + Extension-Owned Visual (B)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax.

**Goal:** (C) Add a generic core mechanism so any custom **entry** (`pi.appendEntry`, non-LLM-context, factory-registered) renders inline as an A2UI surface — then (B) move the cache-miss notice's visual entirely into the extension as an A2UI widget, removing the bespoke `CacheMissNotice.tsx` React component and its per-type registration.

**Context / current branch state:** `claude/cache-miss-extension` already has: the worker extension (`cache-miss-notices.ts`, `on("message_end")` → `appendEntry("cache_miss_notice", miss)`), a bespoke main-thread renderer (`src/ui/renderers/CacheMissNotice.tsx` + a `builtins.tsx` registration), the detector (`src/agent/cache-miss.ts`, kept), and the old core implementation already removed. This plan replaces the bespoke renderer with the generic-A2UI path.

**Why C is needed (research findings):**
- The A2UI **surface** is only `surfaceRuntime.materialize()`d for `sendMessage`/`CustomMessage` (`installCustomMessageEntryInterceptor` in `pi-rpc-server.ts`). `appendEntry`/`CustomEntry` (`installCustomEntryInterceptor`) forwards `custom_entry_appended` but **never materializes a surface** — so today a custom entry can only be rendered by a main-thread React renderer (option A).
- `CustomMessage` (the shared `role/type === "custom"` renderer) is used by both paths; without a registered React renderer it shows a `[custom: type]` fallback.
- `undo-redo` also uses `appendEntry` (`undo_checkpoint`/`redo_checkpoint`) with **no** widget factory — so C must be **factory-gated**: only entries whose `customType` has a registered widget factory get a surface. Others keep the existing fallback.
- `CustomEntry` is **non-LLM-context** → it is not in `messagesFromHistory` (which reconstructs from context `role`s) → the notice is **live-only on resume**, matching the prior (ephemeral, wire-event) baseline. **No history/resume plumbing is required.**

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`), React 19, Vitest (node+jsdom), Playwright, Android emulator suite, `@earendil-works/pi-*` `0.80.10`, PiDroid A2UI widget builders (`src/agent/widgets/tree.ts`).

## Global Constraints

- **Factory-gated materialization:** a custom entry gets a surface (and `hasSurface: true`) **only** when `surfaceRuntime.hasRenderer(customType)`. This preserves `undo-redo` and any other factory-less custom entry on the existing `[custom]` fallback.
- **No history/resume changes** (`materializeFromHistory` untouched) — non-context custom entries are live-only, same as before.
- **Notice visual moves to the extension** as an A2UI `Text`/`Card` tree (via `surface.create`). Styling is limited to what the A2UI catalog `Text` supports — accepted tradeoff for extension-owned UI.
- **Android mandatory** for the worker-side changes (`pi-rpc-server.ts`, the extension) — but no emulator here, so the Android spec is written + typechecked + committed as an artifact with the on-device run reported BLOCKED (the user runs it on a device).
- **Keep** `src/agent/cache-miss.ts` + `tests/cache-miss.test.ts`; keep the `MOCK_CACHE` sentinel.
- TS strict / `verbatimModuleSyntax` / `noUnusedLocals` / `noUnusedParameters`; no leftover unused imports after the renderer removal.
- **Branch:** `claude/cache-miss-extension` (existing); commit directly after each task's tests pass.
- Test commands as usual (`npx vitest run`, `npm test`, `npm run build`, `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npx playwright test`, `npm run test:android`).

---

## Task 1 (C): Generic custom-entry surface materialization

Make `appendEntry` custom entries render as A2UI surfaces when their type has a registered widget factory.

**Files:**
- Modify: `src/agent/pi-rpc-server.ts` (`installCustomEntryInterceptor` → materialize + `hasSurface`)
- Modify: `src/pi-rpc/types.ts` (`custom_entry_appended` gains `hasSurface?: boolean`)
- Modify: `src/ui/ChatView.tsx` (`case "custom_entry_appended"` threads `hasSurface`)
- Modify: `src/ui/MessageList.tsx` (`custom` `ChatEntry` gains `hasSurface?`; pass to `CustomMessage`)
- Modify: `src/ui/renderers/CustomMessage.tsx` (render `A2uiSurfaceContainer` when `hasSurface`)
- Test: `tests/custom-entry-surface.test.tsx` (new — CustomMessage renders A2uiSurfaceContainer when hasSurface, `[custom]` fallback otherwise)

- [ ] **Step 1: Write the failing CustomMessage test**

Create `tests/custom-entry-surface.test.tsx`:

```tsx
// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { CustomMessage } from "../src/ui/renderers/CustomMessage";

afterEach(cleanup);

describe("CustomMessage hasSurface", () => {
  it("renders an A2UI surface container when hasSurface is true", () => {
    const { container } = render(<CustomMessage entryId="e1" type="cache_miss_notice" data={{}} hasSurface={true} />);
    // A2uiSurfaceContainer renders a surface root element keyed by the entry.
    expect(container.querySelector("[data-a2ui-surface], .a2ui-surface")).not.toBeNull();
    // The [custom] fallback tag must NOT be shown.
    expect(container.textContent).not.toMatch(/\[custom:/);
  });

  it("falls back to the [custom: type] tag when hasSurface is false and no renderer is registered", () => {
    const { container } = render(<CustomMessage entryId="e2" type="undo_checkpoint" data={{ action: "undo" }} hasSurface={false} />);
    expect(container.textContent).toMatch(/\[custom: undo_checkpoint\]/);
  });
});
```

(Adjust the surface-container selector in Step 1 to whatever real marker `A2uiSurfaceContainer` renders — inspect `src/ui/renderers/A2uiSurfaceContainer.tsx` for its root element/testid/class and assert on that. If it renders nothing until surface ops arrive, assert instead that the `[custom]` fallback is ABSENT when `hasSurface` — the key behavior is "hasSurface ⇒ not the fallback tag".)

Run: `npx vitest run tests/custom-entry-surface.test.tsx` — Expected: FAIL (`CustomMessage` has no `hasSurface` prop yet).

- [ ] **Step 2: Wire the worker interceptor** (`pi-rpc-server.ts` `installCustomEntryInterceptor`)

In the `patched` function that currently sends `custom_entry_appended`, compute factory presence and materialize a surface when present. Mirror the `custom_message` interceptor's `syncRenderers()` + `materialize()` usage:

```ts
        const entryId = original.call(this, customType, data);
        syncRenderers();
        const hasSurface = surfaceRuntime.hasRenderer(customType);
        sendEvent(port, {
          type: "custom_entry_appended",
          entryId,
          customType,
          data: data ?? null,
          hasSurface,
        });
        if (hasSurface) {
          surfaceRuntime.materialize({
            entryId,
            customType,
            display: true,
            content: "",
            details: data ?? null,
          });
        }
        return entryId;
```

(Match the exact existing variable names/structure of the current `installCustomEntryInterceptor` — it already has `original`, `customType`, `data`, and calls `sendEvent`. Add `syncRenderers()`, the `hasSurface` computation, the `hasSurface` field on the event, and the gated `materialize`. `syncRenderers`/`surfaceRuntime` are already in scope — same closure as the custom_message interceptor.)

- [ ] **Step 3: Wire type** (`src/pi-rpc/types.ts`)

Add `hasSurface?: boolean;` to the `custom_entry_appended` `PiRpcEvent` member.

- [ ] **Step 4: ChatView** — in `case "custom_entry_appended":` add `hasSurface: event.hasSurface,` to the pushed `kind:"custom"` entry.

- [ ] **Step 5: MessageList** — add `hasSurface?: boolean` to the `custom` `ChatEntry` union member, and pass `hasSurface={entry.hasSurface}` in the `renderEntry` `case "custom":` `<CustomMessage … />`.

- [ ] **Step 6: CustomMessage** — add `hasSurface?: boolean` to `CustomMessageProps`; at the top of the component, when `hasSurface` is true, render the surface container:

```tsx
import { surfaceIdForEntry } from "../a2ui/protocol";
import { A2uiSurfaceContainer } from "./A2uiSurfaceContainer";
// …
export function CustomMessage({ entryId, type, data, hasSurface }: CustomMessageProps) {
  if (hasSurface) {
    return <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />;
  }
  // …existing getMessageRenderer + [custom] fallback…
}
```

- [ ] **Step 7: Run tests + typecheck + full suite**

Run: `npx vitest run tests/custom-entry-surface.test.tsx` — PASS.
Run: `npm run build` — 0 errors.
Run: `npm test` — PASS (no regressions; `undo-redo`/other custom entries unaffected).

- [ ] **Step 8: Commit**

```bash
git add src/agent/pi-rpc-server.ts src/pi-rpc/types.ts src/ui/ChatView.tsx src/ui/MessageList.tsx src/ui/renderers/CustomMessage.tsx tests/custom-entry-surface.test.tsx
git commit -m "feat(a2ui): render custom entries (appendEntry) as A2UI surfaces when a factory is registered

Generic, factory-gated: an extension that registers a widget factory for a
custom type AND appends a custom entry of that type now gets inline,
non-LLM-context A2UI rendering. Factory-less custom entries (e.g. undo-redo
checkpoints) keep the existing [custom: type] fallback. Enables extensions to
own their custom-entry UI with no per-feature core renderer."
```

---

## Task 2 (B): Extension owns the notice visual (A2UI widget); remove the bespoke renderer

**Files:**
- Modify: `src/extensions-default/cache-miss-notices.ts` (register a widget factory building an A2UI `Text` notice)
- Delete: `src/ui/renderers/CacheMissNotice.tsx`, `tests/renderers/cache-miss-notice.test.tsx`
- Modify: `src/ui/renderers/builtins.tsx` (remove the `cache_miss_notice` registration + the `CacheMissNotice` import)
- Test: extend `tests/cache-miss-extension.test.ts` (assert the widget factory is registered and builds the expected Text tree)

**Interfaces:**
- Consumes: `Text` (and optionally `Card`) from `../agent/widgets/tree`; `Widget`, `CustomMessageLite` from `../agent/widgets/widget`; `Surface` from `../agent/widgets/surface`; `CacheMiss`, `CACHE_TTL_MS` from `../agent/cache-miss`.

- [ ] **Step 1: Extend the extension test** (in `tests/cache-miss-extension.test.ts`)

Add a fake `pi` that also captures `registerMessageRenderer`, and assert (a) the factory is registered for `"cache_miss_notice"`, and (b) invoking it with a miss + a fake surface calls `surface.create` with a tree whose text contains the expected notice string. Sketch:

```ts
it("registers a widget factory that builds a cache-miss Text notice", () => {
  let factory: any;
  const pi = {
    on: () => {},
    appendEntry: () => {},
    registerMessageRenderer: (type: string, f: any) => { if (type === "cache_miss_notice") factory = f; },
  } as any;
  cacheMissNoticesFactory(pi);
  expect(factory).toBeDefined();
  const created: any[] = [];
  const surface = { create: (tree: any) => created.push(tree) } as any;
  const widget = factory({ entryId: "e", customType: "cache_miss_notice", display: true, content: "", details: { missedTokens: 25000, missedCost: 0.12, idleMs: 100, modelChanged: false } }, surface);
  widget.render(surface);
  expect(JSON.stringify(created[0])).toMatch(/cache miss/i);
  expect(JSON.stringify(created[0])).toMatch(/25k/);
});
```

(Also add `registerMessageRenderer` to the `makePi()` helper used by the existing 4 cases so they keep passing.)

Run: `npx vitest run tests/cache-miss-extension.test.ts` — Expected: FAIL (no factory registered yet).

- [ ] **Step 2: Rewrite the extension** to register a widget factory + build the A2UI notice. `src/extensions-default/cache-miss-notices.ts`:

```ts
/**
 * cache-miss-notices — built-in extension. On each completed assistant turn it
 * detects a *significant* prompt-cache miss and appends a passive, non-LLM-
 * context custom entry rendered as an A2UI surface (the visual lives here, not
 * in core — see the generic custom-entry surface path in pi-rpc-server.ts).
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { detectCacheMiss, isSignificantMiss, CACHE_TTL_MS, type CacheMiss, type ModelPriceSource } from "../agent/cache-miss";
import { Text } from "../agent/widgets/tree";
import type { Widget, CustomMessageLite } from "../agent/widgets/widget";
import type { Surface } from "../agent/widgets/surface";

function noticeText(m: CacheMiss): string {
  const reason = m.idleMs >= CACHE_TTL_MS ? "cache expired" : m.modelChanged ? "model changed" : "context changed above the cached prefix";
  const tokens = m.missedTokens >= 1000 ? `${Math.round(m.missedTokens / 1000)}k` : `${m.missedTokens}`;
  const cost = m.missedCost >= 0.01 ? ` (~$${m.missedCost.toFixed(2)})` : "";
  return `⚠ cache miss — ${tokens} tokens${cost} reprocessed · ${reason}`;
}

class CacheMissWidget implements Widget {
  constructor(private readonly miss: CacheMiss) {}
  render(surface: Surface): void {
    // A single muted text line. Styling is limited to the A2UI catalog's Text
    // props; the notice content is what matters.
    surface.create(Text(noticeText(this.miss), { variant: "caption" }), {});
  }
  onAction(): void {}
}

export function cacheMissNoticesFactory(pi: ExtensionAPI): void {
  // Widget factory: renders an appended cache_miss_notice custom entry as an
  // A2UI surface (see the factory-gated materialization in pi-rpc-server.ts).
  pi.registerMessageRenderer("cache_miss_notice", (message: CustomMessageLite, _surface: Surface) =>
    new CacheMissWidget(message.details as CacheMiss),
  );

  pi.on("message_end", (event, ctx) => {
    const message = event.message;
    if (message.role !== "assistant") return;
    if (message.stopReason === "aborted" || message.stopReason === "error") return;
    const prices: ModelPriceSource = { getModel: (provider, id) => ctx.modelRegistry.find(provider, id) };
    const miss = detectCacheMiss(ctx.sessionManager.getEntries(), message, prices);
    if (miss && isSignificantMiss(miss)) {
      pi.appendEntry("cache_miss_notice", miss);
    }
  });
}

export default cacheMissNoticesFactory;
```

(Build notes: `pi.registerMessageRenderer` is PiDroid's extension-host method that feeds `surfaceRuntime` — confirm its parameter type accepts the `(message, surface) => Widget` factory; the `sample-formatting.ts` extension casts `pi` to a local interface for it — mirror that cast if the upstream `ExtensionAPI` type doesn't expose the PiDroid-shaped `registerMessageRenderer`. Check the `Text` `variant` value against the A2UI catalog — if `"caption"` isn't a supported variant, drop the props arg or use a supported one; the text still renders either way.)

- [ ] **Step 3: Remove the bespoke renderer**

- Delete `src/ui/renderers/CacheMissNotice.tsx` and `tests/renderers/cache-miss-notice.test.tsx`.
- In `src/ui/renderers/builtins.tsx`, remove the `import { CacheMissNotice }` line and the `registerMessageRenderer("cache_miss_notice", …)` registration.

- [ ] **Step 4: Run tests + typecheck + full suite**

Run: `npx vitest run tests/cache-miss-extension.test.ts` — PASS (5 cases).
Run: `npm run build` — 0 errors (no unused imports left by the removal).
Run: `npm test` — PASS.

- [ ] **Step 5: Commit**

```bash
git add src/extensions-default/cache-miss-notices.ts src/ui/renderers/builtins.tsx tests/cache-miss-extension.test.ts
git rm src/ui/renderers/CacheMissNotice.tsx tests/renderers/cache-miss-notice.test.tsx
git commit -m "feat(ext): cache-miss notice visual as an A2UI widget in the extension

Removes the bespoke core CacheMissNotice React component + its builtins
registration; the extension now registers a widget factory that renders the
notice via the generic custom-entry A2UI surface path. No per-feature core UI."
```

---

## Task 3: Playwright E2E (assert the A2UI-rendered notice text)

The notice now renders inside an A2UI surface (no `.msg-cache-miss` class) — assert on the text.

**Files:**
- Create: `tests/e2e/cache-miss-notice.spec.ts`

- [ ] **Step 1: Write the spec**

```ts
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("cache-miss notice (A2UI extension)", () => {
  test("a real two-turn cache miss renders the notice text via the extension's A2UI widget", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:10000:15000:0:primed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/primed/)).toBeVisible({ timeout: 10_000 });
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:25000:0:0:reprocessed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/reprocessed/)).toBeVisible({ timeout: 10_000 });
    // The notice is A2UI-rendered text (missedTokens 25000 ≥ 20k threshold).
    await expect(page.getByText(/cache miss/i)).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText(/25k/)).toBeVisible({ timeout: 10_000 });
  });
});
```

- [ ] **Step 2: Run**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npx playwright test tests/e2e/cache-miss-notice.spec.ts`
Expected: PASS. This exercises the full path: extension `on("message_end")` → `appendEntry` → factory-gated `materialize` (surface) → `custom_entry_appended{hasSurface}` → `A2uiSurfaceContainer` → A2UI `Text`. If the text isn't found, first confirm (page.locator) how A2UI renders the Text into the DOM and adjust the matcher; debug the SPEC, not the feature, within a 3-attempt budget.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/cache-miss-notice.spec.ts
git commit -m "test(e2e): cache-miss notice renders via the extension's A2UI widget"
```

---

## Task 4: Android on-device spec (artifact)

**Files:**
- Modify: `tests/android/cache-miss-notice.spec.ts`

- [ ] **Step 1** Ensure emulator (`adb devices`); if none, write the artifact + REPORT BLOCKED for the run.
- [ ] **Step 2** Update the spec (keep the boot + credential/model seeding + two-turn `MOCK_CACHE` drive) so the final assertion polls for the notice **text** (`.textContent` includes "cache miss") instead of a `.msg-cache-miss` class (the A2UI surface has no such class). Confirm imports resolve.
- [ ] **Step 3** `npm run build` — 0 errors (the gate here; do NOT run `npm run test:android`).
- [ ] **Step 4** Commit (body: not executed on-device — no emulator in the authoring environment; run via `npm run test:android`).

```bash
git add tests/android/cache-miss-notice.spec.ts
git commit -m "test(android): cache-miss notice via A2UI extension (artifact; on-device run outstanding)"
```

---

## Task 5: Green gate + push

- [ ] **Step 1:** `npm run build` — 0 errors; `npm test` — PASS.
- [ ] **Step 2:** `git push -u origin claude/cache-miss-extension` (retry with backoff on network failure).

---

## Self-Review

**Goal coverage:**
- C: generic, factory-gated custom-entry surface materialization → Task 1 (interceptor + `hasSurface` wire + `CustomMessage`). Reusable by any extension; `undo-redo` unaffected (factory-gated). ✅
- B: notice visual owned by the extension (A2UI `Text` widget); bespoke core renderer removed → Task 2. ✅
- No per-feature core UI remains (no `CacheMissNotice.tsx`, no per-type `builtins.tsx` line); the only core touched is the generic C mechanism. ✅
- E2E/Android updated to assert the A2UI-rendered text → Tasks 3–4. ✅

**Safety:** C is factory-gated (`hasRenderer(customType)`), so factory-less custom entries (`undo_checkpoint`/`redo_checkpoint`) keep the `[custom]` fallback — no regression. No history/resume change (non-context custom entries are live-only, matching the prior baseline).

**Type consistency:** `hasSurface` flows identically through `custom_entry_appended` (types.ts) → ChatView → `ChatEntry` (MessageList) → `CustomMessage`. The widget reads `message.details` (the `CacheMiss` payload appended by the extension). `isSignificantMiss`/`CACHE_TTL_MS`/`CacheMiss` come from the single `cache-miss.ts` source.

**Known tradeoff (accepted):** the notice's styling is limited to the A2UI catalog `Text` (no bespoke `.msg-cache-miss` CSS). Accepted in exchange for extension-owned UI + a reusable generic core mechanism.

**Risk to flag at final review:** whether `A2uiSurfaceContainer` renders the `Text` content into the DOM such that Playwright `getByText(/cache miss/i)` finds it (first exercised by Task 3); and whether PiDroid's `registerMessageRenderer` type accepts the extension's factory without a cast (mirror `sample-formatting.ts` if needed).
