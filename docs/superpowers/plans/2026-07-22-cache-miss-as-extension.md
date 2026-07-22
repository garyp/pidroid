# Cache-Miss Notices as a Built-in Extension — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the core cache-miss-notices implementation (merged in PR #68) with a built-in **extension** that detects significant prompt-cache misses on `message_end` and appends a passive custom transcript entry — moving all feature logic out of the core wire/RPC/UI/settings surface, with no settings toggle.

**Architecture:** A worker-side extension (`src/extensions-default/cache-miss-notices.ts`) subscribes to `pi.on("message_end")`, runs the existing pure detector (`src/agent/cache-miss.ts`, kept) against `ctx.sessionManager.getEntries()` + a `ctx.modelRegistry`-backed price source, and on a **significant** miss calls `pi.appendEntry("cache_miss_notice", miss)` — a `CustomEntry` that is non-LLM-context and persisted. The transcript already renders custom entries generically (`custom_entry_appended` → `kind:"custom"` → `CustomMessage` → the main-thread renderer registry). The **only** core touch is one main-thread renderer registration (`src/ui/renderers/builtins.tsx`) + a small `CacheMissNotice` React component. Everything else the core version added (a dedicated wire event, a `message_end` RPC-server hook, a `cache_miss_notice` `ChatEntry` kind + `ChatView` case, `CacheMissNoticeCard`, the `showCacheMissNotices` setting across types/server/client/SettingsView + boot seed, and the `fireCacheMissNotice` seam) is **removed**.

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`), React 19, Tauri, Vitest (node + jsdom), Playwright, Android emulator vitest suite, `@earendil-works/pi-*` `0.80.10`.

**Reference (research findings this plan is built on):**
- `ExtensionAPI.on("message_end", handler)` → `MessageEndEvent.message: AgentMessage`; handler signature `(event, ctx: ExtensionContext)`. Extension `message_end` handlers fire during `_emitExtensionEvent`, **before** persistence — so `getEntries()` does not yet contain the just-finished message (the detector's precondition holds, same as the core hook did). `todo.ts` uses `pi.on(...)` with `ctx` — precedent.
- `ExtensionContext.sessionManager: ReadonlySessionManager` (includes `getEntries()`); `ExtensionContext.modelRegistry: ModelRegistry` (`find(provider, id): Model | undefined`, `Model.cost.cacheRead`).
- `ExtensionAPI.appendEntry(customType, data)` → PiDroid's `installCustomEntryInterceptor` (`pi-rpc-server.ts`) forwards it as a `custom_entry_appended` event → `ChatView` pushes `{ kind:"custom", type, data }` → `CustomMessage` looks up `getMessageRenderer(type)`. `CustomEntry` is non-LLM-context and persisted.
- The main-thread renderer registry (`src/ui/message-renderer-registry.ts`) is main-thread-only by design; built-ins register in `src/ui/renderers/builtins.tsx` with signature `(data: unknown, entryId: string) => React.ReactNode`. A plain data→React renderer (no A2UI surface) is supported (the `data` arg carries the appended payload).

## Global Constraints

- **No settings toggle.** The extension is always active (registered unconditionally in `worker.ts`, like `todo`/`web-fetch`). Remove the entire `showCacheMissNotices` setting surface.
- **Keep `src/agent/cache-miss.ts` unchanged** — the detector + `isSignificantMiss` + `CACHE_TTL_MS` are reused by the extension (worker) and the renderer (`CACHE_TTL_MS` for the reason label). Its unit test `tests/cache-miss.test.ts` stays.
- **Minimal core:** the feature's only core footprint after this change is (a) the extension file, (b) its `worker.ts` registration line, (c) one `builtins.tsx` renderer registration, (d) the `CacheMissNotice` renderer component. The generic `custom_entry_appended` plumbing is pre-existing and untouched.
- **Persisted notice:** prefer `pi.appendEntry` (CustomEntry, non-context, persisted) over `pi.sendMessage` (CustomMessage, LLM-context). This also means the notice can survive resume if history replay reconstructs custom entries — verify but do not block on it (live rendering is the requirement; persistence is a bonus).
- **Android is mandatory** for the worker-side extension + `worker.ts` change — but no emulator exists in the authoring sandbox, so the Android spec is written + typechecked + committed as an artifact with the on-device run reported BLOCKED (run via `npm run test:android` where a device exists). (The user has an emulator and has run these specs before.)
- **TS strict / `verbatimModuleSyntax` / `noUnusedLocals` / `noUnusedParameters`** — `import type` for type-only symbols; removals must not leave unused imports.
- **Branch:** develop on `claude/cache-miss-extension` (already created off `origin/main`, which contains the merged PR #68). Commit directly after each task's tests pass.
- **Test commands:** `npx vitest run tests/<file>`, `npm test`, `npm run build`, `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npx playwright test tests/e2e/<file>`, `npm run test:android`.

---

## Task 1: Worker-side extension (`cache-miss-notices.ts`)

Detect on `message_end` and append the notice entry.

**Files:**
- Create: `src/extensions-default/cache-miss-notices.ts`
- Modify: `src/agent/worker.ts` (register the factory)
- Test: `tests/cache-miss-extension.test.ts` (new)

**Interfaces:**
- Consumes: `detectCacheMiss`, `isSignificantMiss`, `ModelPriceSource` from `../agent/cache-miss`; `pi.on("message_end")`, `pi.appendEntry`, `ctx.sessionManager.getEntries()`, `ctx.modelRegistry.find()`.
- Produces: `function cacheMissNoticesFactory(pi: ExtensionAPI): void` (default export too).

- [ ] **Step 1: Write the failing unit test**

Create `tests/cache-miss-extension.test.ts`. Drive the factory with a fake `pi` (capturing the `message_end` handler and `appendEntry` calls) and a fake `ctx` (fake `sessionManager.getEntries` + `modelRegistry.find`), then invoke the handler with synthetic messages.

```ts
import { describe, it, expect, vi } from "vitest";
import { cacheMissNoticesFactory } from "../src/extensions-default/cache-miss-notices";

function makePi() {
  let messageEndHandler: ((event: any, ctx: any) => void) | undefined;
  const appendEntry = vi.fn();
  const pi = {
    on: (event: string, handler: any) => { if (event === "message_end") messageEndHandler = handler; },
    appendEntry,
  } as any;
  return { pi, appendEntry, fire: (event: any, ctx: any) => messageEndHandler!(event, ctx) };
}
function asst(input: number, cacheRead: number, cacheWrite: number, timestamp: number, stopReason = "stop") {
  return {
    role: "assistant", provider: "anthropic", model: "claude-haiku-4-5", timestamp, stopReason,
    usage: { input, output: 0, cacheRead, cacheWrite, totalTokens: input + cacheRead + cacheWrite, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
  };
}
function entry(m: any) { return { type: "message", id: "e", parentId: null, timestamp: "t", message: m }; }
function ctxWith(entries: any[]) {
  return { sessionManager: { getEntries: () => entries }, modelRegistry: { find: () => undefined } } as any;
}

describe("cache-miss-notices extension", () => {
  it("appends a cache_miss_notice on a significant miss", () => {
    const { pi, appendEntry, fire } = makePi();
    cacheMissNoticesFactory(pi);
    const prev = entry(asst(10000, 0, 15000, 1000));      // promptTokens 25000
    const missMsg = asst(25000, 0, 0, 2000);              // missedTokens 25000 >= 20000
    fire({ type: "message_end", message: missMsg }, ctxWith([prev]));
    expect(appendEntry).toHaveBeenCalledTimes(1);
    expect(appendEntry).toHaveBeenCalledWith("cache_miss_notice", expect.objectContaining({ missedTokens: 25000, modelChanged: false }));
  });

  it("does NOT append for an insignificant miss (below 20k tokens / $0.10)", () => {
    const { pi, appendEntry, fire } = makePi();
    cacheMissNoticesFactory(pi);
    const prev = entry(asst(5000, 0, 5000, 1000));        // promptTokens 10000
    const smallMiss = asst(9500, 0, 0, 2000);             // missedTokens 9500 < 20000, $0
    fire({ type: "message_end", message: smallMiss }, ctxWith([prev]));
    expect(appendEntry).not.toHaveBeenCalled();
  });

  it("ignores non-assistant messages", () => {
    const { pi, appendEntry, fire } = makePi();
    cacheMissNoticesFactory(pi);
    fire({ type: "message_end", message: { role: "user", content: "hi", timestamp: 1 } }, ctxWith([]));
    expect(appendEntry).not.toHaveBeenCalled();
  });

  it("skips aborted/errored turns", () => {
    const { pi, appendEntry, fire } = makePi();
    cacheMissNoticesFactory(pi);
    const prev = entry(asst(10000, 0, 15000, 1000));
    const aborted = asst(25000, 0, 0, 2000, "aborted");
    fire({ type: "message_end", message: aborted }, ctxWith([prev]));
    expect(appendEntry).not.toHaveBeenCalled();
  });
});
```

Run: `npx vitest run tests/cache-miss-extension.test.ts` — Expected: FAIL (module missing).

- [ ] **Step 2: Write the extension**

Create `src/extensions-default/cache-miss-notices.ts`:

```ts
/**
 * cache-miss-notices — built-in extension. On each completed assistant turn it
 * detects a *significant* prompt-cache miss (tokens that should have been
 * cache-read were reprocessed at full price) and appends a passive, non-LLM-
 * context custom entry to the transcript. Replaces the former core wire-event
 * implementation (PR #68). Detection logic lives in ../agent/cache-miss.ts.
 *
 * Hook: message_end fires before the message is persisted, so
 * ctx.sessionManager.getEntries() does not yet contain it — the exact
 * precondition detectCacheMiss requires (mirrors upstream maybeShowCacheMissNotice).
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { detectCacheMiss, isSignificantMiss, type ModelPriceSource } from "../agent/cache-miss";

export function cacheMissNoticesFactory(pi: ExtensionAPI): void {
  pi.on("message_end", (event, ctx) => {
    const message = event.message;
    if (message.role !== "assistant") return;
    if (message.stopReason === "aborted" || message.stopReason === "error") return;
    // ModelRegistry.find satisfies the detector's minimal price source.
    const prices: ModelPriceSource = { getModel: (provider, id) => ctx.modelRegistry.find(provider, id) };
    const miss = detectCacheMiss(ctx.sessionManager.getEntries(), message, prices);
    if (miss && isSignificantMiss(miss)) {
      pi.appendEntry("cache_miss_notice", miss);
    }
  });
}

export default cacheMissNoticesFactory;
```

(Build note: after `message.role !== "assistant"` returns, TS narrows `message` to the assistant variant, which carries `stopReason` and `usage`; `detectCacheMiss` accepts it structurally. If a narrowing error appears, cast `message as import("@earendil-works/pi-ai").AssistantMessage` at the `detectCacheMiss` call — do not change the detector.)

- [ ] **Step 3: Register the extension in `worker.ts`**

Add the import alongside the other extension-factory imports, and add to the `new OPFSResourceLoader(undefined, extDeps, [ … ])` factory array (near `todo`/`web-fetch`, unconditional — no seam gate):

```ts
    { name: "cache-miss-notices", factory: cacheMissNoticesFactory as never },
```

- [ ] **Step 4: Run tests + typecheck**

Run: `npx vitest run tests/cache-miss-extension.test.ts` — PASS.
Run: `npm run build` — 0 errors.

- [ ] **Step 5: Commit**

```bash
git add src/extensions-default/cache-miss-notices.ts src/agent/worker.ts tests/cache-miss-extension.test.ts
git commit -m "feat(ext): cache-miss-notices as a built-in extension (appendEntry on message_end)"
```

---

## Task 2: Main-thread renderer

Render the appended `cache_miss_notice` custom entry as a subtle notice.

**Files:**
- Create: `src/ui/renderers/CacheMissNotice.tsx`
- Modify: `src/ui/renderers/builtins.tsx` (register the renderer)
- Test: `tests/renderers/cache-miss-notice.test.tsx` (new)

**Interfaces:**
- Consumes: `CACHE_TTL_MS` from `../../agent/cache-miss` (pure module; type-only pi imports, safe in UI).
- Produces: `function CacheMissNotice({ data }: { data: unknown }): JSX.Element`; a registry entry for `"cache_miss_notice"`.

- [ ] **Step 1: Write the failing test**

Create `tests/renderers/cache-miss-notice.test.tsx`:

```tsx
// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { CacheMissNotice } from "../../src/ui/renderers/CacheMissNotice";

afterEach(cleanup);

describe("CacheMissNotice", () => {
  it("renders a subtle notice with token count and cost", () => {
    const { container } = render(<CacheMissNotice data={{ missedTokens: 25000, missedCost: 0.12, idleMs: 100, modelChanged: false }} />);
    const el = container.querySelector(".msg-cache-miss");
    expect(el).not.toBeNull();
    expect(el!.textContent).toMatch(/cache miss/i);
    expect(el!.textContent).toMatch(/25k/);
    expect(el!.textContent).toMatch(/0\.12/);
  });
  it("labels 'cache expired' past the TTL and hides sub-cent cost", () => {
    const { container } = render(<CacheMissNotice data={{ missedTokens: 30000, missedCost: 0.004, idleMs: 6 * 60 * 1000, modelChanged: false }} />);
    const el = container.querySelector(".msg-cache-miss")!;
    expect(el.textContent).toMatch(/expired/i);
    expect(el.textContent).not.toMatch(/\$/); // < $0.01 → no cost segment
  });
  it("labels 'model changed'", () => {
    const { container } = render(<CacheMissNotice data={{ missedTokens: 25000, missedCost: 0.2, idleMs: 100, modelChanged: true }} />);
    expect(container.querySelector(".msg-cache-miss")!.textContent).toMatch(/model changed/i);
  });
});
```

Run: `npx vitest run tests/renderers/cache-miss-notice.test.tsx` — Expected: FAIL.

- [ ] **Step 2: Write the renderer component**

Create `src/ui/renderers/CacheMissNotice.tsx` (ports the removed `CacheMissNoticeCard` rendering, now driven by custom-entry `data`):

```tsx
import { CACHE_TTL_MS } from "../../agent/cache-miss";

interface CacheMissData {
  missedTokens: number;
  missedCost: number;
  idleMs: number;
  modelChanged: boolean;
}

function cacheMissReason(idleMs: number, modelChanged: boolean): string {
  if (idleMs >= CACHE_TTL_MS) return "cache expired";
  if (modelChanged) return "model changed";
  return "context changed above the cached prefix";
}
function formatTokens(n: number): string {
  return n >= 1000 ? `${Math.round(n / 1000)}k` : `${n}`;
}

/** Low-emphasis cache-miss notice, rendered from an extension-appended custom entry. */
export function CacheMissNotice({ data }: { data: unknown }) {
  const d = data as CacheMissData;
  const cost = d.missedCost >= 0.01 ? ` (~$${d.missedCost.toFixed(2)})` : "";
  return (
    <div
      className="msg-cache-miss"
      style={{
        color: "var(--fg-dim)",
        fontFamily: "monospace",
        fontSize: "0.8em",
        fontStyle: "italic",
        padding: "2px 8px",
        margin: "2px 0",
        borderLeft: "2px solid var(--tool-pending, var(--border))",
      }}
    >
      ⚠ cache miss — {formatTokens(d.missedTokens)} tokens{cost} reprocessed · {cacheMissReason(d.idleMs, d.modelChanged)}
    </div>
  );
}
```

- [ ] **Step 3: Register in `builtins.tsx`**

In `src/ui/renderers/builtins.tsx`, add the import and registration (mirroring the existing entries; note this one is a plain data→React renderer, not an A2UI surface):

```tsx
import { CacheMissNotice } from "./CacheMissNotice";

registerMessageRenderer("cache_miss_notice", (data, _entryId) => <CacheMissNotice data={data} />);
```

- [ ] **Step 4: Run test + typecheck**

Run: `npx vitest run tests/renderers/cache-miss-notice.test.tsx` — PASS.
Run: `npm run build` — 0 errors.

- [ ] **Step 5: Commit**

```bash
git add src/ui/renderers/CacheMissNotice.tsx src/ui/renderers/builtins.tsx tests/renderers/cache-miss-notice.test.tsx
git commit -m "feat(ui): render cache_miss_notice custom entry via the renderer registry"
```

---

## Task 3: Remove the core implementation

Strip everything the PR-#68 core version added, keeping only `src/agent/cache-miss.ts` (+ its `tests/cache-miss.test.ts`), the new extension (Task 1), and the new renderer (Task 2). The `MOCK_CACHE` `cacheWrite` sentinel in `src/stubs/llm-fetch-mock.ts` **stays** (used by the E2E/Android in Tasks 4–5).

**Files (remove the cache-miss additions from each):**
- `src/pi-rpc/types.ts`: remove the `cache_miss_notice` `PiRpcEvent` member; remove `showCacheMissNotices?` from `CurrentSettingsResult`; remove the `set_show_cache_miss_notices` command member.
- `src/agent/pi-rpc-server.ts`: remove the `message_end` cache-miss detect+emit block (restore the original `message_end` case); remove `showCacheMissNotices: sm.getShowCacheMissNotices()` from `get_current_settings`; remove the `set_show_cache_miss_notices` handler; remove the `import { detectCacheMiss ... } from "./cache-miss"`.
- `src/agent/worker.ts`: remove the `showCacheMissNotices` boot-seed block (the `getGlobalSettings().showCacheMissNotices === undefined` seed). (Keep the Task 1 extension registration.)
- `src/pi-rpc/client.ts`: remove `onCacheMissNotice` and `setShowCacheMissNotices`.
- `src/ui/ChatView.tsx`: remove the `case "cache_miss_notice":` handler.
- `src/ui/MessageList.tsx`: remove the `cache_miss_notice` `ChatEntry` union member and its `renderEntry` case. (The notice now renders via `kind:"custom"`.)
- `src/ui/renderers/SummaryCards.tsx`: remove `CacheMissNoticeCard`, `cacheMissReason`, `formatTokens` (the ones added for it), and the `CACHE_TTL_MS` import if now unused.
- `src/ui/SettingsView.tsx`: remove the `showCacheMissNotices` state, its `loadSettings` read, its `handleSave` call, and the `#show-cache-miss-notices` checkbox row.
- `src/types/global.d.ts`: remove the `fireCacheMissNotice` seam type.
- `src/App.tsx`: remove both `fireCacheMissNotice` assignments (both boot branches).
- `src/test-seam.ts`: remove the `fireCacheMissNotice` default stub.

**Tests (remove or revert):**
- Delete `tests/cache-miss-emit.test.ts` (the emit-decision test — the extension's decision is covered by Task 1).
- Delete `tests/renderers/cache-miss-notice-card.test.tsx` (replaced by Task 2's renderer test).
- `tests/message-list.test.tsx`: remove the `cache_miss_notice` render test (the member is gone).
- `tests/pi-rpc-wire-contracts.test.ts`: revert the `showCacheMissNotices` additions (fixture `getShowCacheMissNotices`, the allowlist entry, the typeof assertion, the mapping test).
- `tests/settings-view.test.tsx` and `tests/pi-rpc-sessions.test.ts`: remove the `setShowCacheMissNotices`/`getShowCacheMissNotices` mock members added for the toggle.
- **Keep** `tests/cache-miss.test.ts` (detector + `isSignificantMiss`).

- [ ] **Step 1: Do the removals** per the lists above. Use `grep -rn "cache_miss_notice\|CacheMissNotice\b\|showCacheMissNotices\|set_show_cache_miss_notices\|fireCacheMissNotice\|onCacheMissNotice\|setShowCacheMissNotices\|getShowCacheMissNotices\|CacheMissNoticeCard\|cacheMissReason" src/ tests/` to find every reference; after removal this grep must return **only** the new extension (`src/extensions-default/cache-miss-notices.ts`), the new renderer (`src/ui/renderers/CacheMissNotice.tsx`, `builtins.tsx`), their tests, `src/agent/cache-miss.ts` (which has no such identifiers itself), and the `MOCK_CACHE` sentinel usages. Watch for now-unused imports (`noUnusedLocals`/`noUnusedParameters` will fail the build otherwise).

- [ ] **Step 2: Typecheck + full suite**

Run: `npm run build` — Expected: 0 errors (fix any unused-import fallout).
Run: `npm test` — Expected: PASS. The removed tests are gone; `tests/cache-miss.test.ts`, `tests/cache-miss-extension.test.ts`, and `tests/renderers/cache-miss-notice.test.tsx` remain green.

- [ ] **Step 3: Sanity grep** — confirm no dangling references:

```bash
grep -rn "cache_miss_notice" src/ | grep -v "extensions-default/cache-miss-notices\|renderers/CacheMissNotice\|renderers/builtins"
```
Expected: no output (the only `"cache_miss_notice"` string literals left are the extension's `appendEntry` type and the renderer registration).

- [ ] **Step 4: Commit**

```bash
git add -A
git commit -m "refactor: remove core cache-miss implementation, superseded by the extension

Drops the cache_miss_notice wire event, the pi-rpc-server message_end hook,
the ChatView case + MessageList kind, CacheMissNoticeCard, the
showCacheMissNotices setting (types/server/client/SettingsView/boot seed),
and the fireCacheMissNotice seam. Detection (cache-miss.ts) and the
MOCK_CACHE cacheWrite seam are retained."
```

---

## Task 4: Playwright E2E (extension-driven)

Prove the extension renders a notice for a real two-turn miss. No settings toggle.

**Files:**
- Rewrite: `tests/e2e/cache-miss-notice.spec.ts`

- [ ] **Step 1: Rewrite the spec**

Replace `tests/e2e/cache-miss-notice.spec.ts` with a single real-path test (the seam-render test and the toggle-suppression test are removed — no seam, no toggle now):

```ts
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("cache-miss notice (extension)", () => {
  test("a real two-turn cache miss renders a notice via the extension", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    // Turn 1 primes the cache (cacheWrite>0, promptTokens 25000). Turn 2 reprocesses
    // (input 25000, cacheRead 0) → missedTokens 25000 ≥ the 20k significance threshold.
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:10000:15000:0:primed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/primed/)).toBeVisible({ timeout: 10_000 });
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:25000:0:0:reprocessed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/reprocessed/)).toBeVisible({ timeout: 10_000 });
    await expect(page.locator(".msg-cache-miss")).toHaveCount(1, { timeout: 10_000 });
    await expect(page.locator(".msg-cache-miss")).toContainText(/cache miss/i);
    await expect(page.locator(".msg-cache-miss")).toContainText("25k");
  });
});
```

- [ ] **Step 2: Run**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npx playwright test tests/e2e/cache-miss-notice.spec.ts`
Expected: PASS. This exercises the full extension path (worker `on("message_end")` → `appendEntry` → `custom_entry_appended` → registered renderer). If flaky, debug the SPEC (waits/numbers), not the feature; respect a 3-attempt budget.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/cache-miss-notice.spec.ts
git commit -m "test(e2e): cache-miss notice via the extension (real two-turn miss)"
```

---

## Task 5: Android on-device spec (artifact)

**Files:**
- Rewrite: `tests/android/cache-miss-notice.spec.ts`

Mandatory per the worker-side change; no emulator here → write + typecheck + commit, report on-device run BLOCKED (do NOT fake a pass).

- [ ] **Step 1** Ensure an emulator (`$HOME/Android/Sdk/platform-tools/adb devices`); if none, write the artifact and REPORT BLOCKED for the run.

- [ ] **Step 2** Update `tests/android/cache-miss-notice.spec.ts` so it no longer depends on the removed setting/seam. Keep the existing boot + credential/model seeding harness (mirroring `session-resume.spec.ts`) and the two-turn `MOCK_CACHE` drive via `sendPrompt` — the numbers are already the significant scenario (`[MOCK_CACHE:0:10000:15000:0:primed]` then `[MOCK_CACHE:0:25000:0:0:reprocessed]`). It asserts `.msg-cache-miss` renders (now produced by the extension's custom entry rather than the core wire event — the on-device DOM assertion is unchanged). Remove any reference to `showCacheMissNotices`/`fireCacheMissNotice` if present. Confirm imports resolve against `tests/android/helpers/emulator.ts`.

- [ ] **Step 3** `npm run build` — 0 errors (the typecheck gate here). Do NOT run `npm run test:android`.

- [ ] **Step 4** Commit (body: not executed on-device — no emulator in the authoring environment; run via `npm run test:android`):

```bash
git add tests/android/cache-miss-notice.spec.ts
git commit -m "test(android): cache-miss notice via the extension (artifact; on-device run outstanding)"
```

---

## Task 6: Green gate + push

- [ ] **Step 1:** `npm run build` — 0 errors; `npm test` — PASS.
- [ ] **Step 2:** `git push -u origin claude/cache-miss-extension` (retry on network failure with 2s/4s/8s/16s backoff).

---

## Self-Review

**Goal coverage:**
- Feature reimplemented as a built-in extension (`on("message_end")` → detect → `appendEntry`) → Task 1. ✅
- Notice rendered via the generic custom-entry path + one main-thread renderer → Task 2. ✅
- All core wire/RPC/UI/settings/seam surface removed → Task 3 (verified by the sanity grep). ✅
- No settings toggle → the setting surface is removed; the extension is unconditional. ✅
- Detector reused, not duplicated (`cache-miss.ts` kept + its test) → Global Constraints + Task 1/2. ✅
- Significance threshold + reason labels + aborted-turn guard preserved (they moved into the extension + renderer) → Task 1 (`isSignificantMiss`, stopReason guard) + Task 2 (`cacheMissReason`, `>=0.01` cost). ✅
- E2E + Android updated to drive the extension without the toggle → Tasks 4–5. ✅

**Minimal-core check:** post-change, the feature's core footprint is exactly: the extension file, its `worker.ts` registration, the `builtins.tsx` registration, and `CacheMissNotice.tsx` — plus the retained pure `cache-miss.ts`. The `custom_entry_appended` plumbing it rides on is pre-existing and generic (not cache-miss-specific).

**Placeholder scan:** removals are enumerated per-file with a verifying grep; the extension + renderer carry full code. No TBD.

**Type consistency:** the appended payload shape `{ missedTokens, missedCost, idleMs, modelChanged }` (the `CacheMiss` type from `cache-miss.ts`) is what `appendEntry` sends (Task 1) and what `CacheMissNotice` reads as `data` (Task 2); `.msg-cache-miss` class is identical across the renderer (Task 2), E2E (Task 4), and Android (Task 5). `isSignificantMiss`/`CACHE_TTL_MS` are imported from the single `cache-miss.ts` source in both the extension and the renderer.

**Risk to flag at final review (not a code gap):** whether `pi.on("message_end")` handlers are delivered in PiDroid's RPC mode and whether `appendEntry` from within an event handler reaches the transcript at runtime — both are asserted by the research (todo.ts uses `on(...)`; `installCustomEntryInterceptor` forwards `appendEntry`) but are first *exercised end-to-end* by the Task 4 Playwright run. If Playwright shows the notice never appears, the likely causes are (a) `message_end` not dispatched to extensions in RPC mode, or (b) `appendEntry` inside a handler not intercepted — investigate there before assuming a test bug. Also verify (bonus, non-blocking) whether the appended custom entry re-renders on resume via `messagesFromHistory`.
