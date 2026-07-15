# A2UI Gap Resolution — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close the remaining spec gaps from the 7-phase A2UI project: generic history reconstruction, session compaction, overlay sizing options, `sendDataModel` flag, `MessageRendererFactory` theme arg, live theme-driven slot widget re-creation, `surface.delete()` read-only fallback, sidebar mobile accessibility, `@pidroid/widgets` import alias, and two test-strategy research documents.

**Architecture:** Worker-side additions (Tasks 1–5) extend existing types and classes in `src/agent/widgets/` and `src/agent/`. Renderer-side additions (Tasks 6–8) extend the React UI without modifying the wire protocol except for one new optional field in `slot_surface_claim`. Task 9 adds a TypeScript/Vite path alias so worker-side code can `import { ... } from "@pidroid/widgets"`. Tasks 10–11 produce decision documents rather than code.

**Tech Stack:** TypeScript (strict, `noUnusedLocals`/`noUnusedParameters`), Vitest (unit/node env), Playwright (E2E), React 19, `@a2ui/react`/`@a2ui/web_core`, Vite, OPFS node-fs stub, Pi RPC.

---

## Completion summary (2026-06-06)

All 11 tasks were executed. CI green. Divergences from spec:

**Task 2 — compaction wired and activated.** `registerCompactableType` is callable on `piUIContext` in `pi-rpc-server.ts` and the algorithm + unit tests are complete. Initially `sample-checklist.ts` did not register "checklist" as a compactable type, leaving `compactionRegistrations` empty at runtime — that gap was closed in follow-up commits `ca5c670`, `5c5d45e`, and `e1687b7`, which register "checklist" from `sample-checklist.ts` and wire `registerCompactableType` through `ExtensionHostDeps`.

**Task 7 — `deletedMsg` field added beyond spec.** The plan's `SurfaceState` spec had `deleted: boolean` only. The implementation added `deletedMsg: A2uiWireMessage | undefined` to preserve the `deleteSurface` op in `getAllMessages()` (used by the SC7 test seam) without forwarding it into `MessageProcessor` (which crashes on `deleteSurface`). Required for correctness; the plan didn't anticipate this MessageProcessor constraint.

**Task 8 — extra CSS specificity rule.** The plan's CSS didn't account for the mobile media query (`display: none`) hiding `.slot-panel.slot-sidebar` inside the drawer. An override rule was added: `.sidebar-drawer .slot-panel.slot-sidebar { display: block; width: auto; border-left: none; }`.

**Task 10 — concrete outcome.** Decision: Option B (data-model binding + autoCommit round-trip only; no native date-picker interaction). A concrete SC6 test was added to `tests/e2e/a2ui-phase3.spec.ts`. The plan's document template was a skeleton; the actual doc is fully resolved.

**Task 11 — different decision than plan's example.** The plan's scaffold suggested Option B (perceptual diff with threshold). Analysis chose **Option C** (no snapshots; rely on DOM assertions): `ubuntu-latest` is a floating image and the maintenance cost of pixel baselines outweighs the value for inline-style components. No gallery fixture or visual spec were created (only needed for Options A/B). Decision doc is at `docs/superpowers/decisions/2026-06-05-screenshot-regression-strategy.md` (date reflects actual write date).

---

## File map

| File | Action | Responsible for |
|------|--------|-----------------|
| `src/agent/widgets/reconstruct.ts` | **Create** | Generic `reconstructFromHistory<T>` |
| `src/agent/widgets/checklist/reconstruct.ts` | Modify | Delegate to generic helper |
| `src/agent/session-compactor.ts` | **Create** | Compaction algorithm + type registry |
| `src/agent/widgets/surface.ts` | Modify | `sendDataModel` option on `create()` |
| `src/agent/widgets/widget.ts` | Modify | `Theme` import + `theme` arg on `MessageRendererFactory` |
| `src/agent/widgets/surface-runtime.ts` | Modify | Store current theme; pass it to factories |
| `src/agent/widgets/slot-runtime.ts` | Modify | Store factories for re-creation; `OverlayOptions`; `custom()` update |
| `src/agent/pi-rpc-server.ts` | Modify | Wire `setTheme` to `surfaceRuntime`; expose `registerCompactableType` on `ctx.ui`; run compaction at boot |
| `src/extensions-default/sample-checklist.ts` | Modify | Accept `theme` arg in factory |
| `src/pi-rpc/types.ts` | Modify | Add `options?` to `slot_surface_claim` |
| `src/ui/a2ui/slot-surface-store.ts` | Modify | Store `options?: OverlayOptions` per slot entry |
| `src/ui/a2ui/surface-store.ts` | Modify | Track soft-deleted in-chat surfaces |
| `src/ui/renderers/SlotPanel.tsx` | Modify | Read `OverlayOptions` from store; pass to `OverlayPanel` |
| `src/ui/renderers/A2uiSurfaceContainer.tsx` | Modify | Render read-only overlay when surface is soft-deleted |
| `src/ui/ChatView.tsx` | Modify | Sidebar toggle button + drawer on narrow viewports |
| `src/styles.css` | Modify | Sidebar drawer CSS |
| `src/agent/widgets/index.ts` | **Create** | `@pidroid/widgets` barrel export |
| `tsconfig.json` | Modify | Add `paths` alias |
| `vite.config.ts` | Modify | Add Vite resolve alias |
| `tests/reconstruct.test.ts` | **Create** | Unit tests for generic helper |
| `tests/session-compactor.test.ts` | **Create** | Unit tests for compaction algorithm |
| `docs/superpowers/decisions/2026-06-04-datetime-input-e2e-strategy.md` | **Create** | DateTimeInput test strategy decision |
| `docs/superpowers/decisions/2026-06-04-screenshot-regression-strategy.md` | **Create** | Screenshot/regression strategy decision |

---

## Task 1: Generic `reconstructFromHistory<T>` utility

**Purpose:** Replace the checklist-specific `reconstructItems` with a generic helper any extension can use; migrate `checklist/reconstruct.ts` to delegate to it.

**Files:**
- Create: `src/agent/widgets/reconstruct.ts`
- Modify: `src/agent/widgets/checklist/reconstruct.ts`
- Create: `tests/reconstruct.test.ts`

- [ ] **Step 1: Write the failing tests**

Create `tests/reconstruct.test.ts`:

```typescript
import { describe, it, expect } from "vitest";
import { reconstructFromHistory } from "../src/agent/widgets/reconstruct";

interface FakeItem { id: string; value: string }

function makeVisible(customType: string, id: string, value: string) {
  return { customType, display: true, details: { id, value } };
}
function makeHidden(customType: string, id: string, value: string) {
  return { customType, display: false, details: { id, value } };
}

describe("reconstructFromHistory", () => {
  it("returns empty map for empty history", () => {
    const result = reconstructFromHistory<FakeItem>([], "foo", (d) => d.id);
    expect(result.size).toBe(0);
  });

  it("returns empty map when no matching customType", () => {
    const history = [makeVisible("bar", "1", "v1")];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.size).toBe(0);
  });

  it("returns display:true entry when no snapshot exists", () => {
    const history = [makeVisible("foo", "1", "original")];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "original" });
  });

  it("prefers display:false snapshot over display:true entry", () => {
    const history = [
      makeVisible("foo", "1", "original"),
      makeHidden("foo", "1", "snapshot"),
    ];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "snapshot" });
  });

  it("uses the LATEST display:false snapshot when multiple exist", () => {
    const history = [
      makeVisible("foo", "1", "original"),
      makeHidden("foo", "1", "snap1"),
      makeHidden("foo", "1", "snap2"),
    ];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "snap2" });
  });

  it("keeps only the first display:true entry per key", () => {
    const history = [
      makeVisible("foo", "1", "first"),
      makeVisible("foo", "1", "second"),
    ];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "first" });
  });

  it("handles multiple independent keys", () => {
    const history = [
      makeVisible("foo", "a", "va"),
      makeHidden("foo", "b", "vb"),
      makeVisible("foo", "b", "vb-initial"),
    ];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("a")).toEqual({ id: "a", value: "va" });
    expect(result.get("b")).toEqual({ id: "b", value: "vb" });
  });

  it("ignores entries with missing details", () => {
    const history = [{ customType: "foo", display: true }];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.size).toBe(0);
  });

  it("ignores entries for other customTypes", () => {
    const history = [makeVisible("bar", "1", "v"), makeVisible("foo", "2", "v2")];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.has("1")).toBe(false);
    expect(result.get("2")).toEqual({ id: "2", value: "v2" });
  });

  it("supports legacy role='custom' entries alongside type='custom_message' entries", () => {
    const legacy = { role: "custom", customType: "foo", display: true, details: { id: "1", value: "legacy" } };
    const result = reconstructFromHistory<FakeItem>([legacy], "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "legacy" });
  });
});
```

- [ ] **Step 2: Run tests to confirm they fail**

```bash
npx vitest run tests/reconstruct.test.ts
```

Expected: FAIL — `Cannot find module '../src/agent/widgets/reconstruct'`

- [ ] **Step 3: Implement `reconstructFromHistory<T>`**

Create `src/agent/widgets/reconstruct.ts`:

```typescript
/**
 * Generic session-history reconstruction utility.
 *
 * Scans the raw session history for entries matching a given `customType`.
 * For each distinct key (produced by `keyFn`), prefers the latest
 * `display:false` snapshot; falls back to the first `display:true` entry.
 *
 * This is the spec's Section 6 "thin utility" — call it explicitly inside
 * a message renderer factory; it does not hook session lifecycle events.
 */

interface CustomLike {
  customType?: string;
  display?: boolean;
  details?: unknown;
}

function isCustomEntry(entry: unknown, customType: string): entry is CustomLike {
  if (!entry || typeof entry !== "object") return false;
  const e = entry as Record<string, unknown>;
  const matchesType = e.customType === customType;
  return matchesType && ("role" in e || "type" in e || true); // role/type variants accepted
}

export function reconstructFromHistory<T>(
  history: unknown[],
  customType: string,
  keyFn: (details: T) => string,
): Map<string, T> {
  const firstVisible = new Map<string, T>();
  const latestHidden = new Map<string, T>();

  for (const raw of history) {
    if (!isCustomEntry(raw, customType)) continue;
    if (raw.details === undefined || raw.details === null) continue;
    const details = raw.details as T;
    let key: string;
    try {
      key = keyFn(details);
    } catch {
      continue; // malformed details — skip
    }
    if (raw.display === false) {
      latestHidden.set(key, details); // later entries overwrite earlier ones
    } else if (!firstVisible.has(key)) {
      firstVisible.set(key, details); // keep only first visible per key
    }
  }

  // Merge: hidden snapshots take precedence over the initial visible entry.
  const result = new Map<string, T>(firstVisible);
  for (const [key, details] of latestHidden) {
    result.set(key, details);
  }
  return result;
}
```

- [ ] **Step 4: Run tests to confirm they pass**

```bash
npx vitest run tests/reconstruct.test.ts
```

Expected: all tests PASS.

- [ ] **Step 5: Migrate `checklist/reconstruct.ts` to use the generic helper**

Replace the body of `src/agent/widgets/checklist/reconstruct.ts` with:

```typescript
import { reconstructFromHistory } from "../reconstruct";

export interface ChecklistItem {
  id: string;
  label: string;
  done: boolean;
}

interface ChecklistDetails {
  listId: string;
  items: ChecklistItem[];
}

/**
 * Rebuild checklist items for a given listId from session history.
 * Thin wrapper over reconstructFromHistory — kept for backwards compatibility.
 */
export function reconstructItems(history: unknown[], listId: string): ChecklistItem[] {
  const map = reconstructFromHistory<ChecklistDetails>(
    history,
    "checklist",
    (d) => d.listId,
  );
  return map.get(listId)?.items ?? [];
}
```

- [ ] **Step 6: Run the full test suite to confirm no regressions**

```bash
npm test
```

Expected: PASS (same pass count as before this task).

- [ ] **Step 7: Android verification** (MANDATORY — `src/agent/**` was modified)

```bash
npm run test:android:bash
```

Expected: green. If emulator is unavailable, report BLOCKED — do not skip.

- [ ] **Step 8: Commit**

```bash
git add src/agent/widgets/reconstruct.ts src/agent/widgets/checklist/reconstruct.ts tests/reconstruct.test.ts
git commit -m "feat(a2ui): generic reconstructFromHistory<T> helper; migrate checklist to use it"
```

---

## Task 2: Session compaction

**Purpose:** Let extensions register which `customType`s are safe to compact. At worker boot, the runtime filters redundant `display:false` snapshots from the in-memory history view so `reconstructFromHistory` only ever scans the minimal set. Physical JSONL rewrite is a follow-up; this task delivers the algorithm, registration API, and in-memory application.

**Files:**
- Create: `src/agent/session-compactor.ts`
- Modify: `src/agent/pi-rpc-server.ts` (wire `registerCompactableType` into `ctx.ui`; apply compaction after session load)
- Modify: `src/pi-rpc/types.ts` (add `registerCompactableType` to `ExtensionUIContext`)
- Create: `tests/session-compactor.test.ts`

- [ ] **Step 1: Write the failing tests**

Create `tests/session-compactor.test.ts`:

```typescript
import { describe, it, expect } from "vitest";
import { compactHistory, type CompactionRegistration } from "../src/agent/session-compactor";

interface Snap { id: string; v: number }

const vis = (id: string, v: number) => ({ customType: "snap", display: true,  details: { id, v } });
const hid = (id: string, v: number) => ({ customType: "snap", display: false, details: { id, v } });

const reg: CompactionRegistration = {
  customType: "snap",
  keyFn: (d: unknown) => (d as Snap).id,
};

describe("compactHistory", () => {
  it("leaves history unchanged when no registrations", () => {
    const h = [vis("a", 1), hid("a", 2)];
    expect(compactHistory(h, [])).toEqual(h);
  });

  it("keeps display:true entries always", () => {
    const h = [vis("a", 1), hid("a", 2), hid("a", 3)];
    const out = compactHistory(h, [reg]);
    expect(out.filter((e) => (e as { display: boolean }).display === true)).toHaveLength(1);
  });

  it("keeps only the latest display:false snapshot per key", () => {
    const h = [vis("a", 1), hid("a", 2), hid("a", 3)];
    const out = compactHistory(h, [reg]);
    const hidden = out.filter((e) => (e as { display: boolean }).display === false);
    expect(hidden).toHaveLength(1);
    expect((hidden[0] as { details: Snap }).details.v).toBe(3);
  });

  it("compacts independently per key", () => {
    const h = [hid("a", 1), hid("a", 2), hid("b", 10), hid("b", 11)];
    const out = compactHistory(h, [reg]);
    const hidden = out.filter((e) => (e as { display: boolean }).display === false);
    expect(hidden).toHaveLength(2);
    const aSnap = hidden.find((e) => (e as { details: Snap }).details.id === "a");
    const bSnap = hidden.find((e) => (e as { details: Snap }).details.id === "b");
    expect((aSnap as { details: Snap }).details.v).toBe(2);
    expect((bSnap as { details: Snap }).details.v).toBe(11);
  });

  it("preserves order of remaining entries", () => {
    const h = [vis("a", 1), hid("a", 2), vis("b", 10), hid("a", 3)];
    const out = compactHistory(h, [reg]);
    // Entries in original order: vis("a",1), vis("b",10), hid("a",3)
    expect(out).toHaveLength(3);
    expect((out[0] as { display: boolean }).display).toBe(true);
    expect((out[1] as { display: boolean }).display).toBe(true);
    expect((out[2] as { display: boolean }).display).toBe(false);
  });

  it("skips entries with missing details without throwing", () => {
    const h = [{ customType: "snap", display: false }, hid("a", 1)];
    expect(() => compactHistory(h, [reg])).not.toThrow();
  });

  it("does not compact unregistered customTypes", () => {
    const h = [
      { customType: "other", display: false, details: { id: "x", v: 1 } },
      { customType: "other", display: false, details: { id: "x", v: 2 } },
    ];
    const out = compactHistory(h, [reg]); // reg is for "snap", not "other"
    expect(out).toHaveLength(2);
  });
});
```

- [ ] **Step 2: Run tests to confirm they fail**

```bash
npx vitest run tests/session-compactor.test.ts
```

Expected: FAIL — `Cannot find module '../src/agent/session-compactor'`

- [ ] **Step 3: Implement the compaction module**

Create `src/agent/session-compactor.ts`:

```typescript
export interface CompactionRegistration {
  customType: string;
  keyFn: (details: unknown) => string;
}

interface EntryLike {
  customType?: string;
  display?: boolean;
  details?: unknown;
}

/**
 * Compacts a session history array in-memory.
 *
 * For each registered customType: among entries with `display === false`
 * sharing the same key, keeps only the LAST one per key. Display:true
 * entries and unregistered types are never touched.
 *
 * Returns a new array (does not mutate the input). Relative order of
 * surviving entries is preserved.
 */
export function compactHistory(
  history: unknown[],
  registrations: CompactionRegistration[],
): unknown[] {
  if (registrations.length === 0) return history;

  // Build a set of indices to drop.
  const drop = new Set<number>();

  for (const { customType, keyFn } of registrations) {
    // Collect (index, key) for every matching display:false entry.
    const hiddenByKey = new Map<string, number[]>();
    for (let i = 0; i < history.length; i++) {
      const e = history[i] as EntryLike;
      if (e?.customType !== customType || e.display !== false) continue;
      if (e.details === undefined || e.details === null) continue;
      let key: string;
      try {
        key = keyFn(e.details);
      } catch {
        continue;
      }
      const bucket = hiddenByKey.get(key) ?? [];
      bucket.push(i);
      hiddenByKey.set(key, bucket);
    }
    // Keep only the last index per key; mark earlier ones for removal.
    for (const indices of hiddenByKey.values()) {
      for (let j = 0; j < indices.length - 1; j++) {
        drop.add(indices[j]);
      }
    }
  }

  return history.filter((_, i) => !drop.has(i));
}
```

- [ ] **Step 4: Run tests to confirm they pass**

```bash
npx vitest run tests/session-compactor.test.ts
```

Expected: all tests PASS.

- [ ] **Step 5: Wire `registerCompactableType` into the worker**

`ExtensionUIContext` is an upstream type from `@earendil-works/pi-coding-agent` and cannot be modified. PiDroid uses cast patterns (`as unknown as ExtensionUIContext["method"]`) to add PiDroid-specific methods. Follow the same pattern.

In `src/agent/pi-rpc-server.ts`, add a backing store near the top of the worker scope (alongside `surfaceRuntime` / `slotRuntime`):

```typescript
import type { CompactionRegistration } from "./session-compactor";

const compactionRegistrations: CompactionRegistration[] = [];
```

Find the `piUIContext` object literal (search for `const piUIContext: ExtensionUIContext = {`). Add `registerCompactableType` as a new property — it won't be in the upstream type, so use a cast on the full assignment:

```typescript
// Change:
const piUIContext: ExtensionUIContext = {
// To:
const piUIContext = {
```

Then add the new method inside the object literal:

```typescript
  registerCompactableType<T>(customType: string, keyFn: (details: T) => string): void {
    compactionRegistrations.push({
      customType,
      keyFn: keyFn as (details: unknown) => string,
    });
  },
```

Finally, change the type annotation at the usage site where `piUIContext` is passed to extensions (find where it is typed or cast to `ExtensionUIContext`) to use `as ExtensionUIContext`. The pattern already exists for other methods: `}) as unknown as ExtensionUIContext["custom"]` — add `registerCompactableType` the same way if a method-level cast is needed, or cast the whole object at the end:

```typescript
} as unknown as ExtensionUIContext;
```

- [ ] **Step 6: Apply compaction at session boot**

Add the import at the top of `src/agent/pi-rpc-server.ts`:

```typescript
import { compactHistory } from "./session-compactor";
```

In `pi-rpc-server.ts`, find the `materializeFromHistory` function (line ~633). It currently does:

```typescript
const entries = (session.sessionManager as unknown as { getEntries?: () => unknown[] }).getEntries?.() ?? [];
const lite: CustomMessageLite[] = [];
for (const entry of entries) {
```

Apply compaction to `entries` before the loop:

```typescript
const rawEntries = (session.sessionManager as unknown as { getEntries?: () => unknown[] }).getEntries?.() ?? [];
// Apply compaction rules registered by extensions before materializing surfaces.
// Removes superseded display:false snapshots so reconstructFromHistory is fast.
const entries = compactHistory(rawEntries, compactionRegistrations);
const lite: CustomMessageLite[] = [];
for (const entry of entries) {
```

- [ ] **Step 7: Run the full test suite**

```bash
npm test
```

Expected: PASS.

- [ ] **Step 8: Android verification** (MANDATORY — `src/agent/**` was modified)

```bash
npm run test:android:bash
```

Expected: green. If emulator is unavailable, report BLOCKED — do not skip.

- [ ] **Step 9: Commit**

```bash
git add src/agent/session-compactor.ts src/pi-rpc/types.ts src/agent/pi-rpc-server.ts tests/session-compactor.test.ts
git commit -m "feat(a2ui): session compaction — registration API + algorithm + boot-time in-memory application"
```

---

## Task 3: `sendDataModel` opt-in surface flag

**Purpose:** Let extensions opt into the A2UI `sendDataModel` mode where the renderer attaches the entire client data model to every action message. Currently `autoCommit` is the only option; this adds `sendDataModel` as the correct A2UI protocol term alongside it.

**Files:**
- Modify: `src/agent/widgets/surface.ts`

- [ ] **Step 1: Write the failing test**

Add to a new file `tests/surface.test.ts` (or append to an existing surface test if one exists — check first with `ls tests/surface*.test.ts`):

```typescript
import { describe, it, expect, vi } from "vitest";
import { Surface } from "../src/agent/widgets/surface";
import type { A2uiWireMessage } from "../src/ui/a2ui/protocol";
import { Text } from "../src/agent/widgets/tree";

function collectEmits(): { messages: A2uiWireMessage[]; sink: (m: A2uiWireMessage) => void } {
  const messages: A2uiWireMessage[] = [];
  return { messages, sink: (m) => messages.push(m) };
}

describe("Surface.create sendDataModel option", () => {
  it("does not include sendDataModel when option is omitted", () => {
    const { messages, sink } = collectEmits();
    const s = new Surface("test-surface", sink);
    s.create(Text("hello"), {});
    const cs = messages.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBeUndefined();
  });

  it("includes sendDataModel:true in createSurface when option is set", () => {
    const { messages, sink } = collectEmits();
    const s = new Surface("test-surface", sink);
    s.create(Text("hello"), {}, { sendDataModel: true });
    const cs = messages.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBe(true);
  });

  it("autoCommit still works (backwards compat)", () => {
    const { messages, sink } = collectEmits();
    const s = new Surface("test-surface", sink);
    s.create(Text("hello"), {}, { autoCommit: true });
    const cs = messages.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBe(true);
  });
});
```

- [ ] **Step 2: Run test to confirm it fails**

```bash
npx vitest run tests/surface.test.ts
```

Expected: FAIL on the `sendDataModel:true` assertion.

- [ ] **Step 3: Update `Surface.create()` options**

In `src/agent/widgets/surface.ts`, update the `create` signature and the `createSurfaceMsg` call:

```typescript
// Before:
create(
  rootBuilder: TreeNode,
  initialData: Record<string, unknown>,
  options?: { autoCommit?: boolean },
): void {
  // ...
  this.emit(
    createSurfaceMsg(
      this.surfaceId,
      PIDROID_CATALOG_ID,
      options?.autoCommit ? { sendDataModel: true } : undefined,
    ),
  );

// After:
create(
  rootBuilder: TreeNode,
  initialData: Record<string, unknown>,
  options?: { autoCommit?: boolean; sendDataModel?: boolean },
): void {
  // ...
  const wantsDataModel = options?.autoCommit === true || options?.sendDataModel === true;
  this.emit(
    createSurfaceMsg(
      this.surfaceId,
      PIDROID_CATALOG_ID,
      wantsDataModel ? { sendDataModel: true } : undefined,
    ),
  );
```

- [ ] **Step 4: Run tests**

```bash
npx vitest run tests/surface.test.ts && npm test
```

Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/widgets/surface.ts tests/surface.test.ts
git commit -m "feat(a2ui): add sendDataModel opt-in to Surface.create() options"
```

---

## Task 4: `MessageRendererFactory` theme arg

**Purpose:** Close the factory-signature divergence: slot factories already receive `theme: Theme`; in-chat `MessageRendererFactory` does not. Add the `theme` parameter so both factory types are uniform, and wire `SurfaceRuntime` to hold and pass the current theme.

**Files:**
- Modify: `src/agent/widgets/widget.ts`
- Modify: `src/agent/widgets/surface-runtime.ts`
- Modify: `src/agent/pi-rpc-server.ts`
- Modify: `src/extensions-default/sample-checklist.ts`

- [ ] **Step 1: Write the failing unit test**

Add to a new file `tests/surface-runtime.test.ts`:

```typescript
import { describe, it, expect, vi } from "vitest";
import { SurfaceRuntime } from "../src/agent/widgets/surface-runtime";
import type { Theme } from "../src/agent/widgets/slot-runtime";
import type { CustomMessageLite, MessageRendererFactory } from "../src/agent/widgets/widget";

const DARK: Theme = { colorScheme: "dark" };
const LIGHT: Theme = { colorScheme: "light" };

function makeMsg(entryId: string): CustomMessageLite {
  return { entryId, customType: "test", display: true, content: "", details: null };
}

describe("SurfaceRuntime theme", () => {
  it("passes the current theme to factory on materialize", () => {
    const emit = vi.fn();
    const runtime = new SurfaceRuntime(emit);
    runtime.setTheme(DARK);

    const capturedThemes: Theme[] = [];
    const factory: MessageRendererFactory = (_msg, _surface, theme) => {
      capturedThemes.push(theme);
      return { render: vi.fn(), onAction: vi.fn() };
    };
    runtime.registerRenderer("test", factory);
    runtime.materialize(makeMsg("e1"));

    expect(capturedThemes).toEqual([DARK]);
  });

  it("uses the theme at the time of materialize (not registration time)", () => {
    const emit = vi.fn();
    const runtime = new SurfaceRuntime(emit);
    runtime.setTheme(DARK);

    const capturedThemes: Theme[] = [];
    const factory: MessageRendererFactory = (_msg, _surface, theme) => {
      capturedThemes.push(theme);
      return { render: vi.fn(), onAction: vi.fn() };
    };
    runtime.registerRenderer("test", factory);
    runtime.setTheme(LIGHT); // change theme after registration
    runtime.materialize(makeMsg("e1"));

    expect(capturedThemes).toEqual([LIGHT]);
  });
});
```

- [ ] **Step 2: Run test to confirm it fails**

```bash
npx vitest run tests/surface-runtime.test.ts
```

Expected: FAIL — `SurfaceRuntime has no method setTheme` or theme arg not accepted by factory type.

- [ ] **Step 3: Update `MessageRendererFactory` type in `widget.ts`**

In `src/agent/widgets/widget.ts`, import `Theme` from slot-runtime and add the `theme` argument:

```typescript
import type { Surface } from "./surface";
import type { A2uiActionMessage } from "../../ui/a2ui/protocol";
import type { Theme } from "./slot-runtime";

export interface CustomMessageLite {
  entryId: string;
  customType: string;
  display: boolean;
  content: string | unknown[];
  details: unknown;
}

export interface Widget {
  render(surface: Surface): void;
  onAction(action: A2uiActionMessage): void;
}

export type MessageRendererFactory = (
  message: CustomMessageLite,
  surface: Surface,
  theme: Theme,
) => Widget;
```

- [ ] **Step 4: Update `SurfaceRuntime` to hold and pass the current theme**

In `src/agent/widgets/surface-runtime.ts`:

```typescript
import { Surface, type EmitSink } from "./surface";
import { surfaceIdForEntry, type A2uiActionMessage, type A2uiErrorMessage } from "../../ui/a2ui/protocol";
import type { CustomMessageLite, MessageRendererFactory, Widget } from "./widget";
import type { Theme } from "./slot-runtime";

const DEFAULT_THEME: Theme = { colorScheme: "dark" };

export class SurfaceRuntime {
  private readonly factories = new Map<string, MessageRendererFactory>();
  private readonly widgets = new Map<string, Widget>();
  private readonly surfaces = new Map<string, Surface>();
  private readonly customTypes = new Map<string, string>();
  private currentTheme: Theme = DEFAULT_THEME;

  constructor(private readonly emit: EmitSink) {}

  setTheme(theme: Theme): void {
    this.currentTheme = theme;
  }

  registerRenderer(customType: string, factory: MessageRendererFactory): void {
    if (this.factories.has(customType)) {
      console.warn(
        `[a2ui] customType '${customType}' re-registered; replacing previous factory (last-write-wins).`,
      );
    }
    this.factories.set(customType, factory);
  }

  hasRenderer(customType: string): boolean {
    return this.factories.has(customType);
  }

  materialize(message: CustomMessageLite): void {
    if (message.display === false) return;
    const factory = this.factories.get(message.customType);
    if (!factory) return;

    const surfaceId = surfaceIdForEntry(message.entryId);
    if (this.widgets.has(surfaceId)) return;

    const surface = new Surface(surfaceId, this.emit);
    const widget = factory(message, surface, this.currentTheme);
    this.surfaces.set(surfaceId, surface);
    this.widgets.set(surfaceId, widget);
    this.customTypes.set(surfaceId, message.customType);
    widget.render(surface);
  }

  materializeAll(messages: CustomMessageLite[]): void {
    for (const m of messages) this.materialize(m);
  }

  dispatchAction(action: A2uiActionMessage): void {
    const widget = this.widgets.get(action.surfaceId);
    if (!widget) {
      console.warn(`[a2ui] no widget for surfaceId '${action.surfaceId}'; dropping action '${action.name}'.`);
      return;
    }
    try {
      widget.onAction(action);
    } catch (err) {
      console.error(`[a2ui] widget.onAction threw for surfaceId '${action.surfaceId}':`, err);
    }
  }

  dispatchError(error: A2uiErrorMessage): void {
    const customType = this.customTypes.get(error.surfaceId) ?? "unknown";
    const detail = error.expression != null
      ? `expression='${error.expression}'`
      : error.path != null
        ? `path='${error.path}'`
        : "";
    const detailPart = detail ? ` ${detail}` : "";
    console.error(
      `[a2ui] ${error.code} — extension='${customType}' surfaceId='${error.surfaceId}'${detailPart} message='${error.message}'`,
    );
  }

  reset(): void {
    this.widgets.clear();
    this.surfaces.clear();
    this.customTypes.clear();
  }
}
```

- [ ] **Step 5: Wire `surfaceRuntime.setTheme()` in `pi-rpc-server.ts`**

Find the `case "a2ui_theme_changed":` handler (line ~1323). It currently only calls `slotRuntime.setTheme(...)`. Add the same call for `surfaceRuntime`:

```typescript
case "a2ui_theme_changed":
  slotRuntime.setTheme({ colorScheme: command.colorScheme });
  surfaceRuntime.setTheme({ colorScheme: command.colorScheme });
  break;
```

- [ ] **Step 6: Update `sample-checklist.ts` factory to accept the theme arg**

In `src/extensions-default/sample-checklist.ts`, update the `registerMessageRenderer` factory signature. The factory currently ignores `_surface` — extend this to also accept (and ignore for now) `_theme`:

```typescript
piX.registerMessageRenderer("checklist", (message, _surface, _theme) => {
```

Also update the local cast interface `PiDroidChecklistExt` to reflect the new 3-arg signature:

```typescript
interface PiDroidChecklistExt {
  registerMessageRenderer(
    customType: string,
    factory: (message: CustomMessageLite, surface: Surface, theme: import("../agent/widgets/slot-runtime").Theme) => ChecklistWidget,
  ): void;
  // ... rest unchanged
}
```

- [ ] **Step 7: Run tests**

```bash
npx vitest run tests/surface-runtime.test.ts && npm test
```

Expected: all PASS. TypeScript compile check:

```bash
npm run build
```

Expected: no type errors.

- [ ] **Step 8: Android verification** (MANDATORY — `src/agent/**` was modified)

```bash
npm run test:android:bash
```

Expected: green. If emulator is unavailable, report BLOCKED — do not skip.

- [ ] **Step 9: Commit**

```bash
git add src/agent/widgets/widget.ts src/agent/widgets/surface-runtime.ts src/agent/pi-rpc-server.ts src/extensions-default/sample-checklist.ts tests/surface-runtime.test.ts
git commit -m "feat(a2ui): add theme arg to MessageRendererFactory; wire SurfaceRuntime.setTheme()"
```

---

## Task 5: Live slot widget re-creation on theme change

**Purpose:** When the app theme changes, existing slot widgets receive only the new CSS variables. For widgets that consult the `Theme` object at factory time (e.g. to choose icon variants or conditional layouts), re-invoke the factory with the updated theme. Store each slot's factory so `setTheme()` can re-create it.

**Files:**
- Modify: `src/agent/widgets/slot-runtime.ts`

- [ ] **Step 1: Write the failing unit test**

Add to `tests/slot-runtime.test.ts` (create if it doesn't exist):

```typescript
import { describe, it, expect, vi } from "vitest";
import { SlotRuntime } from "../src/agent/widgets/slot-runtime";
import type { Theme, WidgetFactory } from "../src/agent/widgets/slot-runtime";

const DARK: Theme = { colorScheme: "dark" };
const LIGHT: Theme = { colorScheme: "light" };

function makeEmit() { return vi.fn(); }
function makeClaim() { return vi.fn(); }
function makeRelease() { return vi.fn(); }

describe("SlotRuntime.setTheme re-creation", () => {
  it("does not recreate anything when no slots are active", () => {
    const claim = makeClaim();
    const rt = new SlotRuntime(makeEmit(), claim, makeRelease());
    rt.setTheme(LIGHT);
    expect(claim).not.toHaveBeenCalled();
  });

  it("calls dispose on the old widget when theme changes", () => {
    const dispose = vi.fn();
    const factory: WidgetFactory = vi.fn(() => ({ dispose }));
    const rt = new SlotRuntime(makeEmit(), makeClaim(), makeRelease());
    rt.setSlot("sidebar", "main", factory);
    rt.setTheme(LIGHT);
    expect(dispose).toHaveBeenCalledOnce();
  });

  it("creates a new widget with the new theme after setTheme", () => {
    const receivedThemes: Theme[] = [];
    const factory: WidgetFactory = vi.fn((_, theme) => {
      receivedThemes.push(theme);
      return {};
    });
    const rt = new SlotRuntime(makeEmit(), makeClaim(), makeRelease());
    rt.setSlot("sidebar", "main", factory);
    rt.setTheme(LIGHT);
    expect(receivedThemes).toEqual([DARK, LIGHT]);
  });

  it("emits a new slot_surface_claim after re-creation", () => {
    const claim = makeClaim();
    const factory: WidgetFactory = vi.fn(() => ({}));
    const rt = new SlotRuntime(makeEmit(), claim, makeRelease());
    rt.setSlot("sidebar", "main", factory);
    claim.mockClear();
    rt.setTheme(LIGHT);
    expect(claim).toHaveBeenCalledOnce();
  });

  it("re-creates all active slots on setTheme", () => {
    const factory = vi.fn(() => ({}));
    const claim = makeClaim();
    const rt = new SlotRuntime(makeEmit(), claim, makeRelease());
    rt.setSlot("header", "h", factory);
    rt.setSlot("footer", "f", factory);
    claim.mockClear();
    rt.setTheme(LIGHT);
    expect(claim).toHaveBeenCalledTimes(2);
  });
});
```

- [ ] **Step 2: Run test to confirm it fails**

```bash
npx vitest run tests/slot-runtime.test.ts
```

Expected: FAIL — `dispose` not called / only one theme received.

- [ ] **Step 3: Update `SlotRuntime` to store factories and re-create on theme change**

Replace the `entries` map type and update `setSlot` and `setTheme` in `src/agent/widgets/slot-runtime.ts`:

```typescript
export class SlotRuntime {
  private readonly entries = new Map<string, {
    surface: Surface;
    widget: SlotWidget;
    factory: WidgetFactory;
    slot: SurfaceSlot;
    key: string;
  }>();
  private currentTheme: Theme = DEFAULT_THEME;

  constructor(
    private readonly emitOp: EmitSink,
    private readonly emitClaim: (slot: SurfaceSlot, key: string, surfaceId: string) => void,
    private readonly emitRelease: (slot: SurfaceSlot, key: string) => void,
  ) {}

  setTheme(theme: Theme): void {
    this.currentTheme = theme;
    // Re-create all active slot widgets with the new theme.
    // Snapshot entries before iteration because setSlot mutates the map.
    // Skip overlay entries — overlays are short-lived and their factory
    // closures already captured the done() callback; re-creation would
    // invoke a synthetic factory that returns the already-disposed widget.
    const toRecreate = [...this.entries.values()].filter((e) => e.slot !== "overlay");
    for (const { slot, key, factory } of toRecreate) {
      this.setSlot(slot, key, factory);
    }
  }

  setSlot(slot: SurfaceSlot, key: string, factory: WidgetFactory | undefined): void {
    const mapKey = `${slot}:${key}`;
    const existing = this.entries.get(mapKey);
    if (existing) {
      existing.widget.dispose?.();
      this.entries.delete(mapKey);
      this.emitRelease(slot, key);
    }
    if (factory === undefined) return;
    const surfaceId = surfaceIdForSlot(slot, key);
    const surface = new Surface(surfaceId, this.emitOp);
    const widget = factory(surface, this.currentTheme);
    this.entries.set(mapKey, { surface, widget, factory, slot, key });
    this.emitClaim(slot, key, surfaceId);
  }

  // custom(), dispatchAction(), and reset() remain unchanged.
```

The `custom()` method uses overlays (unique UUIDs per call) and doesn't need re-creation on theme change — overlay lifetimes are short.

- [ ] **Step 4: Run tests**

```bash
npx vitest run tests/slot-runtime.test.ts && npm test
```

Expected: all PASS.

- [ ] **Step 5: Android verification** (MANDATORY — `src/agent/**` was modified)

```bash
npm run test:android:bash
```

Expected: green. If emulator is unavailable, report BLOCKED — do not skip.

- [ ] **Step 6: Commit**

```bash
git add src/agent/widgets/slot-runtime.ts tests/slot-runtime.test.ts
git commit -m "feat(a2ui): re-create slot widgets with new theme when setTheme() is called"
```

---

## Task 6: `OverlayOptions` — extension-controlled overlay dimensions

**Purpose:** The `OverlayPanel` currently hardcodes `maxWidth: 480px; maxHeight: 80vh` for all overlays. Extensions should be able to pass `width` and `maxHeight` CSS values through `ctx.ui.custom()`. The `visible()` callback from the spec is not included here — it is a renderer-side function that cannot cross the worker boundary.

**Files:**
- Modify: `src/agent/widgets/slot-runtime.ts`
- Modify: `src/pi-rpc/types.ts`
- Modify: `src/ui/a2ui/slot-surface-store.ts`
- Modify: `src/ui/renderers/SlotPanel.tsx`

- [ ] **Step 1: Write the failing E2E test**

Add to `tests/e2e/a2ui-gap-resolution.spec.ts` (create new file):

```typescript
import { test, expect } from "@playwright/test";
import { bootAndSend } from "./fixtures/helpers"; // adjust import to match project helpers

test("overlay respects custom width from OverlayOptions", async ({ page }) => {
  await bootAndSend(page, "/overlay-wide");
  // The sample-slot-widget extension (or a test extension) should open a
  // custom overlay with width:"600px".  Wait for the overlay panel to appear.
  const panel = page.locator(".overlay-panel");
  await expect(panel).toBeVisible({ timeout: 5000 });
  const box = await panel.boundingBox();
  expect(box?.width).toBeGreaterThanOrEqual(580);
  expect(box?.width).toBeLessThanOrEqual(620);
});

test("overlay uses default dimensions when OverlayOptions is omitted", async ({ page }) => {
  await bootAndSend(page, "/overlay-default");
  const panel = page.locator(".overlay-panel");
  await expect(panel).toBeVisible({ timeout: 5000 });
  const box = await panel.boundingBox();
  // Default maxWidth is 480px — rendered width should be at most 480
  expect(box?.width).toBeLessThanOrEqual(490);
});
```

> **Before running:** check `tests/e2e/fixtures/helpers.ts` (or equivalent) for the project's page-boot helper. Adapt the test to use whatever pattern the existing phase-2 through phase-7 E2E tests use for launching and driving the UI. The test needs a command or extension that opens an overlay — examine `src/extensions-default/sample-slot-widget.ts` and add a `/overlay-wide` command there that calls `ctx.ui.custom(factory, { overlay: true, overlayOptions: { width: "600px" } })` if one doesn't exist.

- [ ] **Step 2: Add `OverlayOptions` type to `slot-runtime.ts` and update `custom()`**

In `src/agent/widgets/slot-runtime.ts`, add the type and update `custom<T>`:

```typescript
export interface OverlayOptions {
  /** CSS width value, e.g. "400px" or "90vw". Defaults to "480px". */
  width?: string;
  /** CSS max-height value, e.g. "70vh". Defaults to "80vh". */
  maxHeight?: string;
}

// Update OverlayFactory signature to receive OverlayOptions (no change — factory receives done only)
// Update custom() to accept options:

custom<T>(factory: OverlayFactory<T>, options?: OverlayOptions): Promise<T> {
  return new Promise<T>((resolve) => {
    const slot: SurfaceSlot = "overlay";
    const key = crypto.randomUUID();
    const mapKey = `${slot}:${key}`;
    const surfaceId = surfaceIdForSlot(slot, key);
    const surface = new Surface(surfaceId, this.emitOp);
    const done = (result: T): void => {
      const entry = this.entries.get(mapKey);
      if (entry) {
        entry.widget.dispose?.();
        this.entries.delete(mapKey);
        this.emitRelease(slot, key);
      }
      resolve(result);
    };
    const widget = factory(surface, this.currentTheme, done);
    // Store as a slot entry; factory is a one-shot overlay (no re-creation on theme change needed).
    this.entries.set(mapKey, { surface, widget, factory: () => widget, slot, key });
    this.emitClaim(slot, key, surfaceId, options);
  });
}
```

Update the `emitClaim` callback type in the constructor:

```typescript
constructor(
  private readonly emitOp: EmitSink,
  private readonly emitClaim: (slot: SurfaceSlot, key: string, surfaceId: string, options?: OverlayOptions) => void,
  private readonly emitRelease: (slot: SurfaceSlot, key: string) => void,
) {}
```

And update the non-overlay `setSlot` to call `emitClaim` without options:

```typescript
this.emitClaim(slot, key, surfaceId); // no options for non-overlay slots
```

- [ ] **Step 3: Update the `slot_surface_claim` event type in `src/pi-rpc/types.ts`**

```typescript
// Before:
| { type: "slot_surface_claim"; slot: SurfaceSlot; key: string; surfaceId: string }

// After:
| { type: "slot_surface_claim"; slot: SurfaceSlot; key: string; surfaceId: string; options?: import("../agent/widgets/slot-runtime").OverlayOptions }
```

- [ ] **Step 4: Update `pi-rpc-server.ts` to pass `options` in the claim callback**

Find the `SlotRuntime` constructor call (line ~206–213) and update the `emitClaim` lambda:

```typescript
const slotRuntime = new SlotRuntime(
  emitSurfaceOp,
  (slot: SurfaceSlot, key: string, surfaceId: string, options) =>
    sendEvent(port, { type: "slot_surface_claim", slot, key, surfaceId, options }),
  (slot: SurfaceSlot, key: string) =>
    sendEvent(port, { type: "slot_surface_release", slot, key }),
);
```

Find the `piUIContext.custom` wiring (search for `slotRuntime.custom`). It is currently cast with `as unknown as ExtensionUIContext["custom"]`. Update it so it forwards the `overlayOptions` arg from the upstream `custom()` call into `slotRuntime.custom()`. `ExtensionUIContext.custom` is an upstream type — do NOT modify it. Instead, adapt the lambda to extract `overlayOptions` from the args before casting:

```typescript
custom: ((...args: Parameters<ExtensionUIContext["custom"]>) => {
  const [factory, options] = args;
  return slotRuntime.custom(factory as OverlayFactory<unknown>, options?.overlayOptions);
}) as unknown as ExtensionUIContext["custom"],
```

Check the upstream `ExtensionUIContext["custom"]` signature to confirm the `options` parameter shape (it likely has `overlay: true; overlayOptions?: { ... }`). Read `node_modules/@earendil-works/pi-coding-agent/dist/` or the type definitions to confirm before writing the lambda.

- [ ] **Step 5: Update `SlotSurfaceStore` to store options**

In `src/ui/a2ui/slot-surface-store.ts`:

1. Add the import at the top:

```typescript
import type { OverlayOptions } from "../../agent/widgets/slot-runtime";
```

2. Change the existing private `interface SlotEntry` to a public exported interface with the new `options` field:

```typescript
// Change:
interface SlotEntry {
  key: string;
  surfaceId: string;
}
// To:
export interface SlotEntry {
  key: string;
  surfaceId: string;
  options?: OverlayOptions;
}
```

3. In the `attach()` subscriber, update the `slot_surface_claim` handler to carry options:

```typescript
if (idx >= 0) updated[idx] = { key, surfaceId, options: event.options };
else updated.push({ key, surfaceId, options: event.options });
```

- [ ] **Step 6: Update `OverlayPanel` in `SlotPanel.tsx` to use options**

```typescript
export function OverlayPanel() {
  const surfaces = useSyncExternalStore(
    (listener) => slotSurfaceStore.subscribe(listener),
    () => slotSurfaceStore.getSurfacesForSlot("overlay"),
  );
  if (surfaces.length === 0) return null;
  return (
    <div
      className="overlay-backdrop"
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 1000,
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        background: "rgba(0,0,0,0.5)",
      }}
    >
      {surfaces.map(({ key, surfaceId, options }) => (
        <div
          key={key}
          className="overlay-panel"
          style={{
            background: "var(--bg)",
            borderRadius: "8px",
            padding: "16px",
            maxWidth: options?.width ?? "480px",
            width: "100%",
            maxHeight: options?.maxHeight ?? "80vh",
            overflow: "auto",
          }}
        >
          <A2uiSurfaceContainer surfaceId={surfaceId} />
        </div>
      ))}
    </div>
  );
}
```

- [ ] **Step 7: Run build + tests**

```bash
npm run build && npm test
```

Expected: no type errors, all unit tests PASS. Run E2E once a test extension with a `/overlay-wide` command exists:

```bash
npm run test:e2e -- --grep "overlay"
```

- [ ] **Step 8: Android verification** (MANDATORY — `src/agent/**` was modified)

```bash
npm run test:android:bash
```

Expected: green. If emulator is unavailable, report BLOCKED — do not skip.

- [ ] **Step 9: Commit**

```bash
git add src/agent/widgets/slot-runtime.ts src/pi-rpc/types.ts src/agent/pi-rpc-server.ts src/ui/a2ui/slot-surface-store.ts src/ui/renderers/SlotPanel.tsx tests/e2e/a2ui-gap-resolution.spec.ts
git commit -m "feat(a2ui): OverlayOptions width/maxHeight — extension-controlled overlay dimensions"
```

---

## Task 7: `surface.delete()` read-only fallback for in-chat surfaces

**Purpose:** When an extension calls `surface.delete()` on an in-chat surface, the spec requires the renderer to show the surface's last state read-only rather than unmounting it. Currently the `MessageProcessor` receives the `deleteSurface` message and removes the surface from its model, rendering blank. Fix: intercept `deleteSurface` in `SurfaceStore` for in-chat surfaces (surfaceId starts with `surface-`) and mark them soft-deleted instead; `A2uiSurfaceContainer` overlays a `pointer-events: none` shield.

**Files:**
- Modify: `src/ui/a2ui/surface-store.ts`
- Modify: `src/ui/renderers/A2uiSurfaceContainer.tsx`

- [ ] **Step 1: Write the failing E2E test**

Add to `tests/e2e/a2ui-gap-resolution.spec.ts`:

```typescript
test("in-chat surface shows read-only after surface.delete()", async ({ page }) => {
  // Use a test extension that creates a checklist surface and then deletes it.
  // After deletion the surface should still be visible but not interactive.
  await bootAndSend(page, "/checklist apples, bananas");
  const surface = page.locator(".a2ui-surface-container").first();
  await expect(surface).toBeVisible({ timeout: 5000 });

  // Now trigger delete via a button in the checklist (or a second command)
  // that calls surface.delete(). Adapt this to the actual test mechanism.
  // After delete:
  const overlay = surface.locator(".surface-deleted-shield");
  await expect(overlay).toBeVisible({ timeout: 3000 });
  // The surface content should still render
  await expect(surface.locator("text=apples")).toBeVisible();
  // Clicking inside should not trigger actions
  const button = surface.locator("button").first();
  await button.click({ force: true });
  // No action was dispatched — verify by checking worker call count via test seam
  // (use window.__pidroidTest.getSurfaceActionCount() if that seam exists, else
  // just assert the shield is present and the surface renders its last state)
});
```

> **Note:** The full E2E test requires a test extension command that calls `surface.delete()`. If one doesn't exist in the extensions, add a `/delete-surface` command to `sample-checklist.ts` that calls `surface.delete()` for the most-recent checklist surface. Adapt the test assertions to use whatever test-seam pattern the existing E2E specs use.

- [ ] **Step 2: Update `SurfaceStore` to track soft-deleted surfaces**

In `src/ui/a2ui/surface-store.ts`, add `deleted` to `SurfaceState` and intercept `deleteSurface` for in-chat surfaces:

```typescript
interface SurfaceState {
  messages: A2uiWireMessage[];
  version: number;
  deleted: boolean;
  listeners: Set<() => void>;
}

// In ensure():
s = { messages: [], version: 0, deleted: false, listeners: new Set() };

// In attach() subscriber, replace the existing handler with:
this.unsubscribe = client.subscribe((event: PiRpcEvent) => {
  if (event.type !== "surface_op") return;
  const state = this.ensure(event.surfaceId);
  // Soft-delete in-chat surfaces on deleteSurface instead of forwarding the
  // message to MessageProcessor (which would remove the surface from its model).
  if (
    event.message.deleteSurface !== undefined &&
    event.surfaceId.startsWith("surface-")
  ) {
    state.deleted = true;
    state.version += 1;
    for (const l of state.listeners) l();
    return;
  }
  state.messages.push(event.message);
  state.version += 1;
  for (const l of state.listeners) l();
});
```

Add a public accessor:

```typescript
isDeleted(surfaceId: string): boolean {
  return this.surfaces.get(surfaceId)?.deleted ?? false;
}
```

Also update `getVersion` to incorporate the `deleted` flag (it already uses `version` which is incremented on delete, so no change needed).

- [ ] **Step 3: Update `A2uiSurfaceContainer` to render a read-only shield**

In `src/ui/renderers/A2uiSurfaceContainer.tsx`, add the `isDeleted` check after the `useSyncExternalStore` subscription. Find the `return` statement at the end of the component and wrap it:

```typescript
// After the existing useSyncExternalStore and useMemo blocks:
const deleted = surfaceStore.isDeleted(surfaceId);

// Modify the return value (find the existing return and wrap):
return (
  <div style={{ position: "relative" }}>
    {/* existing A2uiSurface render */}
    <A2uiSurface surface={surface} />
    {deleted && (
      <div
        className="surface-deleted-shield"
        style={{
          position: "absolute",
          inset: 0,
          pointerEvents: "none",
          // Subtle visual indicator that the surface is archived
          opacity: 0.7,
        }}
        aria-hidden="true"
      />
    )}
  </div>
);
```

> **Implementation note:** the existing component returns `<A2uiSurface surface={surface} />` directly. Wrap both the existing content and the shield in a `position: relative` container. If `surface` is null (before the first `createSurface` message arrives) the existing null-guard already applies; the shield is only relevant after the surface exists and `deleted` is true.

- [ ] **Step 4: Run build + tests**

```bash
npm run build && npm test
```

Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/a2ui/surface-store.ts src/ui/renderers/A2uiSurfaceContainer.tsx tests/e2e/a2ui-gap-resolution.spec.ts
git commit -m "feat(a2ui): soft-delete in-chat surfaces on surface.delete() — show last state read-only"
```

---

## Task 8: Sidebar mobile accessibility

**Purpose:** The `slot-sidebar` CSS panel is `display:none` on viewports ≤767px (mobile portrait on Android). Extensions using the sidebar slot are silently inaccessible. Add a toggle button that appears in the chat area when the sidebar slot has active surfaces and the viewport is narrow; tapping it opens a bottom-drawer overlay that renders `<SlotPanel slot="sidebar" />`.

**Files:**
- Modify: `src/ui/ChatView.tsx`
- Modify: `src/styles.css`

- [ ] **Step 1: Write the failing E2E test**

Add to `tests/e2e/a2ui-gap-resolution.spec.ts`:

```typescript
test("sidebar toggle button appears on narrow viewport when sidebar has a surface", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 }); // iPhone-sized
  await bootAndSend(page, "/set-sidebar"); // command that calls ctx.ui.setWidget("sidebar-key", factory)
  const toggleBtn = page.locator("[data-testid='sidebar-toggle']");
  await expect(toggleBtn).toBeVisible({ timeout: 5000 });
});

test("sidebar drawer opens and renders slot content on narrow viewport", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 });
  await bootAndSend(page, "/set-sidebar");
  await page.locator("[data-testid='sidebar-toggle']").click();
  const drawer = page.locator("[data-testid='sidebar-drawer']");
  await expect(drawer).toBeVisible({ timeout: 3000 });
  // Sidebar content should be rendered inside the drawer
  await expect(drawer.locator(".slot-panel")).toBeVisible();
});

test("sidebar toggle button is hidden on wide viewport", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await bootAndSend(page, "/set-sidebar");
  const toggleBtn = page.locator("[data-testid='sidebar-toggle']");
  await expect(toggleBtn).not.toBeVisible();
});
```

> **Before running:** add a `/set-sidebar` slash command to `src/extensions-default/sample-slot-widget.ts`. Use `ctx.ui.setWidget("sidebar-main", factory, { position: "sidebar" })` — `setWidget` with `position: "sidebar"` maps directly to the sidebar slot in `pi-rpc-server.ts`. The factory should render a simple `Text` component so the test can assert on its presence in the drawer.

- [ ] **Step 2: Add sidebar toggle state to `ChatView.tsx`**

In `src/ui/ChatView.tsx`, import `useSyncExternalStore` (already used there for other things) and `slotSurfaceStore`:

```typescript
import { slotSurfaceStore } from "./a2ui/slot-surface-store";
```

Inside the `ChatView` component, add:

```typescript
const [sidebarOpen, setSidebarOpen] = useState(false);

// Tracks whether the sidebar slot has any active surfaces.
const sidebarSurfaces = useSyncExternalStore(
  (listener) => slotSurfaceStore.subscribe(listener),
  () => slotSurfaceStore.getSurfacesForSlot("sidebar"),
);
const hasSidebar = sidebarSurfaces.length > 0;
```

- [ ] **Step 3: Render the toggle button and drawer**

In `ChatView.tsx`, find the `<SlotPanel slot="sidebar" />` line (inside `.chat-body > .chat-main` or adjacent). Add the toggle button and drawer JSX:

```tsx
{/* Sidebar toggle — visible only on narrow viewports when sidebar has content */}
{hasSidebar && (
  <button
    className="sidebar-toggle"
    data-testid="sidebar-toggle"
    onClick={() => setSidebarOpen((v) => !v)}
    aria-label="Toggle sidebar"
    aria-expanded={sidebarOpen}
  >
    ☰
  </button>
)}

{/* Sidebar drawer — rendered as a bottom sheet on narrow viewports */}
{hasSidebar && sidebarOpen && (
  <div
    className="sidebar-drawer"
    data-testid="sidebar-drawer"
    role="complementary"
    aria-label="Sidebar"
  >
    <div className="sidebar-drawer-header">
      <button
        className="sidebar-drawer-close"
        onClick={() => setSidebarOpen(false)}
        aria-label="Close sidebar"
      >
        ✕
      </button>
    </div>
    <SlotPanel slot="sidebar" />
  </div>
)}
```

Place the toggle button in the chat header area (near the existing session-name/title row) and the drawer at the same DOM level as `.chat-body` so it can be positioned over the chat content.

When `hasSidebar` becomes false (extension removes the widget), reset `sidebarOpen` to false:

```typescript
useEffect(() => {
  if (!hasSidebar) setSidebarOpen(false);
}, [hasSidebar]);
```

- [ ] **Step 4: Add CSS for the toggle button and drawer**

In `src/styles.css`, add:

```css
/* Sidebar toggle — only meaningful on narrow viewports */
.sidebar-toggle {
  display: none;
  background: var(--bg-elevated, var(--bg));
  border: 1px solid var(--border);
  border-radius: 4px;
  padding: 4px 8px;
  cursor: pointer;
  font-size: 1rem;
  line-height: 1;
  color: var(--fg);
}

/* Bottom-sheet drawer for sidebar content on narrow viewports */
.sidebar-drawer {
  display: none;
  position: fixed;
  bottom: 0;
  left: 0;
  right: 0;
  z-index: 500;
  background: var(--bg);
  border-top: 1px solid var(--border);
  border-radius: 12px 12px 0 0;
  max-height: 60vh;
  overflow-y: auto;
  padding: 0 12px 16px;
}

.sidebar-drawer-header {
  display: flex;
  justify-content: flex-end;
  padding: 8px 0;
  position: sticky;
  top: 0;
  background: var(--bg);
}

.sidebar-drawer-close {
  background: none;
  border: none;
  cursor: pointer;
  font-size: 1rem;
  color: var(--fg);
  padding: 4px 8px;
}

@media (max-width: 767px) {
  .sidebar-toggle {
    display: inline-flex;
    align-items: center;
  }

  .sidebar-drawer {
    display: block;
  }
}
```

- [ ] **Step 5: Run build + tests**

```bash
npm run build && npm test && npm run test:e2e -- --grep "sidebar"
```

Expected: type-clean build, unit tests PASS, E2E sidebar tests PASS.

- [ ] **Step 6: Commit**

```bash
git add src/ui/ChatView.tsx src/styles.css tests/e2e/a2ui-gap-resolution.spec.ts
git commit -m "feat(a2ui): sidebar mobile accessibility — toggle button + bottom-sheet drawer on narrow viewports"
```

---

## Task 9: `@pidroid/widgets` import alias

**Purpose:** Extensions currently import widgets via long relative paths like `"../../agent/widgets/card-widget"`. Add a `@pidroid/widgets` alias so extensions can write `import { CardWidget } from "@pidroid/widgets"`. No publishing — the alias resolves to `src/agent/widgets/index.ts` within the monorepo.

**Files:**
- Create: `src/agent/widgets/index.ts`
- Modify: `tsconfig.json`
- Modify: `vite.config.ts`

- [ ] **Step 1: Create the barrel export**

Create `src/agent/widgets/index.ts`:

```typescript
// Worker-side widget library.
// Import via the "@pidroid/widgets" path alias (configured in tsconfig.json
// and vite.config.ts).  Only accessible from extensions running within PiDroid.

export { CardWidget } from "./card-widget";
export type { CardWidgetInit, CardWidgetAction } from "./card-widget";

export { ChecklistWidget } from "./checklist/widget";
export type { ChecklistItem } from "./checklist/reconstruct";

export { FormWidget } from "./form-widget";

export { ProgressWidget } from "./progress-widget";

// Utility
export { reconstructFromHistory } from "./reconstruct";
export { reconstructItems } from "./checklist/reconstruct";

// Types extensions need when writing custom widgets
export type { Widget, MessageRendererFactory, CustomMessageLite } from "./widget";
export type { WidgetFactory, SlotWidget, OverlayFactory, OverlayOptions, Theme } from "./slot-runtime";
export type { Surface } from "./surface";
```

Verify the exported names match the actual exports by reading each file:
- `src/agent/widgets/card-widget.ts` — check `CardWidgetInit` and `CardWidgetAction` names
- `src/agent/widgets/form-widget.ts` — check if default or named export
- `src/agent/widgets/progress-widget.ts` — check export name

Adjust if any names differ.

- [ ] **Step 2: Add TypeScript path alias**

In `tsconfig.json`, add a `paths` entry inside `compilerOptions`:

```json
{
  "compilerOptions": {
    ...existing fields...,
    "paths": {
      "@pidroid/widgets": ["./src/agent/widgets/index.ts"]
    }
  }
}
```

- [ ] **Step 3: Add Vite resolve alias**

In `vite.config.ts`, find the `resolve` config block (or add one) and add the alias. The file already imports `resolve` from `"path"`. Add:

```typescript
// Inside defineConfig({ ... }):
resolve: {
  alias: {
    // existing stubs (if any) ...
    "@pidroid/widgets": resolve(__dirname, "src/agent/widgets/index.ts"),
  },
},
```

If the file already has a `resolve.alias` block, append the entry to the existing object.

- [ ] **Step 4: Verify the alias resolves correctly**

```bash
npm run build
```

Expected: no `Cannot find module '@pidroid/widgets'` errors.

Optionally add a quick import check in `src/extensions-default/sample-checklist.ts` by replacing one direct import with the alias import and confirming it still type-checks:

```typescript
// Replace:
import { ChecklistWidget } from "../agent/widgets/checklist/widget";
// With:
import { ChecklistWidget } from "@pidroid/widgets";
```

Run `npm run build` again to confirm it type-checks.

- [ ] **Step 5: Update AGENTS.md to document the alias**

In the **Conventions** section of `AGENTS.md`, add:

```markdown
- **`@pidroid/widgets`**: Path alias (tsconfig + vite.config) resolving to `src/agent/widgets/index.ts`. Worker-side extensions import pre-built widgets and shared types via this alias. Only accessible from code that runs inside the worker bundle (not renderer code).
```

- [ ] **Step 6: Android verification** (MANDATORY — `src/agent/**` was modified)

```bash
npm run test:android:bash
```

Expected: green. If emulator is unavailable, report BLOCKED — do not skip.

- [ ] **Step 7: Commit**

```bash
git add src/agent/widgets/index.ts tsconfig.json vite.config.ts AGENTS.md
git commit -m "feat(a2ui): add @pidroid/widgets path alias for in-process extension imports"
```

---

## Task 10: DateTimeInput E2E test strategy decision

**Purpose:** `DateTimeInput` E2E tests have been deferred across three phases because the native browser date picker is not reliably automatable with Playwright. Write a concrete decision document so the next implementer has a clear path rather than another deferral.

**Files:**
- Create: `docs/superpowers/decisions/2026-06-04-datetime-input-e2e-strategy.md`

- [ ] **Step 1: Research available strategies**

Before writing the doc, investigate each option in the actual project:

1. **Keyboard/value injection:** Try `page.fill('input[type="date"]', '2026-06-04')` in a scratch Playwright test against the existing `a2ui-phase3.spec.ts` DateTimeInput test scenario. Note whether this works against `@a2ui/react`'s DateTimeInput renderer.

2. **Direct data-model assertion:** Instead of simulating user interaction, test that (a) the component renders with the bound initial value, and (b) an `updateDataModel` call updates the displayed value. Skip testing the native picker interaction entirely.

3. **Mock the picker:** Check if `@a2ui/react`'s `DateTimeInput` accepts a `data-testid` or exposes an underlying `<input>` element that can be set programmatically via `HTMLInputElement.prototype.valueAsDate`.

- [ ] **Step 2: Write the decision document**

Create `docs/superpowers/decisions/2026-06-04-datetime-input-e2e-strategy.md`:

```markdown
# DateTimeInput E2E Test Strategy

**Date:** 2026-06-04  
**Status:** Decision

## Context

DateTimeInput E2E tests have been deferred since Phase 3 because the native
browser date picker (rendered by @a2ui/react's DateTimeInput) is not
straightforwardly automatable via Playwright's click-and-type interface.
The component renders an HTML `<input type="date">` (or `type="datetime-local"`)
whose UI is OS/browser-controlled and not DOM-addressable by default.

## Options Evaluated

### Option A — Direct `input.value` setting via `page.fill()`
`page.fill('input[type="date"]', '2026-06-04')` writes to the underlying
`<input>` directly, bypassing the picker dialog.

**Result:** [Fill in after Step 1 research.]  Works / Does not work because:

### Option B — Scope tests to rendering and data-model binding only
Verify:
- The component renders with the initial bound value from `updateDataModel`.
- A programmatic `updateDataModel` call changes the displayed value.
- Skip testing the picker interaction (that is the @a2ui/react library's job).

**Result:** This is always possible. Covers the PiDroid-specific contract
(data binding via surfaceStore + MessageProcessor) without testing the
browser's native picker UI.

### Option C — `page.evaluate()` to set valueAsDate
```js
await page.evaluate(() => {
  const input = document.querySelector('input[type="date"]');
  const nativeInputValueSetter = Object.getOwnPropertyDescriptor(
    window.HTMLInputElement.prototype, 'value'
  ).set;
  nativeInputValueSetter.call(input, '2026-06-04');
  input.dispatchEvent(new Event('input', { bubbles: true }));
  input.dispatchEvent(new Event('change', { bubbles: true }));
});
```

**Result:** [Fill in after Step 1 research.]

## Decision

[Fill in after Step 1 research. Choose one option and document why. Example:]

**Adopted: Option B (rendering and data-model binding only)**

Testing the native picker dialog is an @a2ui/react concern. PiDroid's contract
is that:
1. `DateTimeInput` renders correctly from the catalog.
2. Bound initial values appear.
3. `updateDataModel` updates the display.

These are covered by the existing Phase 3 unit tests + the catalog registration
check in Phase 3's SC1. No new interaction tests are warranted.

## Action

Add the following to `tests/e2e/a2ui-phase3.spec.ts` (if the chosen option
allows it) or confirm the existing assertions are sufficient:
[Fill in specific test additions based on chosen option.]
```

- [ ] **Step 3: Implement the chosen strategy**

Based on the decision in Step 2, add or update the `DateTimeInput` test coverage in `tests/e2e/a2ui-phase3.spec.ts`. Even if the decision is "Option B — rendering only", add explicit assertions for:
- Initial value binding renders in the DOM
- `updateDataModel` causes a re-render with the new value

- [ ] **Step 4: Commit**

```bash
git add docs/superpowers/decisions/2026-06-04-datetime-input-e2e-strategy.md tests/e2e/a2ui-phase3.spec.ts
git commit -m "docs(a2ui): DateTimeInput E2E test strategy decision + implementation"
```

---

## Task 11: Screenshot/visual regression test strategy

**Purpose:** The spec flagged screenshot/visual-regression testing as "optionally deferrable" until the catalog stabilizes. The catalog is now stable. Write a decision document covering the tradeoffs, a recommended approach, and the maintenance cost on Android WebView vs. Chromium/CI.

**Files:**
- Create: `docs/superpowers/decisions/2026-06-04-screenshot-regression-strategy.md`

- [ ] **Step 1: Investigate Playwright snapshot baseline behavior**

Before writing the doc, run a quick experiment:

```bash
# Generate a baseline screenshot (update if first run)
npx playwright test tests/e2e/a2ui-phase2.spec.ts --update-snapshots
# Then immediately re-run to see if it's stable
npx playwright test tests/e2e/a2ui-phase2.spec.ts
```

Note:
- Whether the screenshot differs between runs on the same machine
- What file format Playwright uses (PNG, in `tests/e2e/__snapshots__/`)
- Whether the CI environment (see `.github/workflows/`) runs Playwright in a Docker image or bare metal
- Whether Android WebView rendering differs from Chromium for any of the catalog components (check `tests/android/a2ui-phase2.spec.ts` — does it already assert visual output?)

- [ ] **Step 2: Write the decision document**

Create `docs/superpowers/decisions/2026-06-04-screenshot-regression-strategy.md`:

```markdown
# Screenshot / Visual Regression Test Strategy

**Date:** 2026-06-04  
**Status:** Decision

## Context

The A2UI spec's test coverage section flags screenshot/visual-regression testing
as "optionally deferrable to a separate project — snapshot baselines need
per-platform regeneration (font/rendering differences between CI and Android
WebView), so the maintenance cost may outweigh the value until the catalog
stabilizes." The catalog (`urn:pidroid:catalog:v1`) is now stable as of Phase 7.

## What we have

- DOM-assertion E2E tests via Playwright (phase 1–7 specs).
- Android emulator tests that verify surface operations over real Pi RPC.
- No snapshot baselines yet.

## Options

### Option A — Playwright `toHaveScreenshot()` on Chromium only (CI-safe)

Use `expect(locator).toHaveScreenshot()` for a gallery of each catalog
component. Generate baselines on Linux CI (Ubuntu) and commit the PNG files.
Android WebView rendering is deliberately excluded (different font metrics).

**Pros:** Catches CSS regressions in the Vite/Tauri web build.  
**Cons:** Does not cover Android WebView rendering. Baseline images must be
regenerated after any CSS change, including theme changes.

### Option B — Perceptual diff with a threshold

Same as Option A but use `toHaveScreenshot({ maxDiffPixelRatio: 0.02 })` to
tolerate minor anti-aliasing / subpixel differences across runs.

### Option C — Skip snapshot tests; rely on DOM assertions

The existing DOM-assertion tests confirm rendering without image snapshots.
Add `toHaveAttribute("aria-*")` and CSS computed-property checks
(`page.evaluate(() => getComputedStyle(el).color)`) for visual properties
that matter (colors, borders).

**Pros:** No baseline maintenance. Works identically on CI and Android.  
**Cons:** Does not catch pure visual regressions (wrong border-radius, icon
clipped, layout overflow).

## Decision

[Fill in after Step 1 research. Example:]

**Adopted: Option B (Playwright toHaveScreenshot on Chromium with 2% threshold)**

The catalog is stable, so baseline churn is low. Android WebView is explicitly
excluded. Baselines are committed to `tests/e2e/__snapshots__/` and updated via
`npx playwright test --update-snapshots` when intentional visual changes land.
A failing snapshot in CI is treated as a mandatory review gate, not an
auto-update.

## Implementation plan (if Option A or B adopted)

1. Add `src/ui/a2ui/__fixtures__/gallery.tsx` — a standalone React page that
   renders each catalog component in its default, active, and error states.
2. Add `tests/e2e/a2ui-visual.spec.ts` — one `toHaveScreenshot()` per component
   variant.
3. Generate baselines on the CI platform: `npx playwright test tests/e2e/a2ui-visual.spec.ts --update-snapshots`.
4. Commit baseline PNGs.
5. Add `npm run test:visual` script: `playwright test tests/e2e/a2ui-visual.spec.ts`.

## Maintenance notes

- Baseline updates are required after: theme color changes, CSS layout changes,
  catalog component property changes, font updates.
- Android WebView rendering parity is tested structurally (DOM assertions in
  `tests/android/`), not visually.
- Material Symbols font is already bundled locally (not CDN), so baselines are
  stable across network conditions.
```

- [ ] **Step 3: If Option A or B adopted, create the gallery fixture and first snapshot spec**

Create `src/ui/a2ui/__fixtures__/Gallery.tsx` with a minimal self-contained page that mounts a subset of catalog components with static data (no worker, no Pi RPC):

```tsx
// Renders catalog components directly for visual regression baseline.
// This is a renderer-only fixture — no worker required.
import { A2uiSurface } from "@a2ui/react/v0_9";
// ... build a few static MessageProcessor instances with known component trees
// Use the same pidroidCatalog from src/ui/a2ui/catalog.tsx
```

Add `tests/e2e/a2ui-visual.spec.ts` with `toHaveScreenshot()` for at least:
- `Text` component (body, h1, h3 variants)
- `Button` component (primary, secondary)
- `CheckBox` component
- `ProgressBar` component
- `Card` component

Run `npx playwright test tests/e2e/a2ui-visual.spec.ts --update-snapshots` to generate baselines.

- [ ] **Step 4: Commit**

```bash
git add docs/superpowers/decisions/2026-06-04-screenshot-regression-strategy.md
# If snapshots generated:
git add tests/e2e/a2ui-visual.spec.ts src/ui/a2ui/__fixtures__/
git add tests/e2e/__snapshots__/
git commit -m "docs(a2ui): screenshot/visual regression strategy decision + initial snapshot baseline"
```

---

## Final verification

After all 11 tasks are complete:

- [ ] **Full test suite green**

```bash
npm test && npm run test:e2e
```

Expected: zero failures.

- [ ] **Type-check clean**

```bash
npm run build
```

Expected: no TypeScript errors.

- [ ] **Android verification** — tasks 1, 2, 4, 5, 6, 7, and 9 touch `src/agent/**` and are subject to the mandatory Android verification rule from AGENTS.md:

```bash
npm run test:android:bash
```

Expected: green. If emulator is unavailable, report BLOCKED — do not skip.

- [ ] **Final commit (if any cleanup needed)**

```bash
git add -p  # stage any residual changes
git commit -m "chore(a2ui): gap resolution cleanup"
```
