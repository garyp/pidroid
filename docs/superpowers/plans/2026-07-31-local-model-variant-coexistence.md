# Local-model variant coexistence Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a device keep both the portable and hardware-optimized (SoC-specific) downloads of a local model on disk at once, so toggling `preferHardwareAcceleratedModels` switches instantly when the target variant is already downloaded, instead of always redownloading. Deletion stays a manual, per-variant user action; downloads a catalog change makes unselectable are swept up automatically.

**Architecture:** Give every variant its own on-disk slot (`models/<id>/<soc>/model.litertlm` instead of one fixed path per model), track on-disk/verify/active-download bookkeeping per `(id, soc)` slot instead of per model id, and let the worker resolve which slot to load the same way the UI does (`selectArtifact`). A pure classifier compares `listDownloads()` rows against the current catalog to find rows nothing can select anymore, and `LocalModelSection`'s existing boot-time reconciliation removes them.

**Tech Stack:** TypeScript, React 19, Vitest, Playwright, existing `@pidroid/plugin-file-downloader` / `@pidroid/plugin-local-llm` guest-js plugins (no native/Kotlin changes in this plan).

## Global Constraints

- No native (Kotlin/Rust) changes — every requirement in the spec is achievable in TypeScript using existing plugin commands (confirmed during design: `listDownloads()` already returns every `DownloadManager` row with `absolutePath`, and `removeDownload(downloadId)` already deletes an arbitrary completed row's file).
- `preferHardwareAcceleratedModels` is stored via the worker's `OPFSSettingsStorage` (`src/agent/opfs-settings-storage.ts`) — the worker is the source of truth and can read it synchronously via `getPreferHardwareModels()`, no cross-realm mirroring needed.
- Manual deletion only for still-valid variants (no TTL/LRU); automatic cleanup only for downloads no catalog entry can select anymore (spec §5).
- Every task must leave `npm run build` (tsc --noEmit + vite build) and `npm test` green — this repo has no tolerance for an intentionally-broken intermediate commit.
- TS strict mode, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters` on.

---

## Current state (verified during planning)

- `modelRelativePath(entry)` (`src/local-llm/catalog.ts:370-372`) returns a fixed `models/<id>/model.litertlm` regardless of variant. Every download lands there; a re-download atomically replaces it (`DownloaderPlugin.kt`'s temp-file + `renameTo` scheme) — this is why a hash-changed redownload never orphans a file today, and this plan preserves that mechanism per-slot.
- `selectArtifact(entry, deviceSoc, preferHardware)` (`src/local-llm/select-variant.ts:30-60`) already returns `{ ..., soc: "portable" | string }` — the natural per-device slot key. A device resolves to at most two slots: `selectArtifact(entry, deviceSoc, false)` (always portable) and `selectArtifact(entry, deviceSoc, true)` (portable, or the one matching hardware variant).
- `LocalModelSection.tsx` bookkeeping (`OnDiskRecord`, verify flag, active-download mapping) is keyed by `entry.id` alone in `localStorage`, and `entryStates` (React state) is keyed by `entry.id` alone — both need to become per-slot.
- `local-model-provider.ts`'s `ensureModelLoaded` (worker side) has no variant awareness at all — it always loads `modelRelativePath(entry)` with no `soc`. `LocalModelProviderDeps` currently only carries `invoke`.
- `worker.ts:392` already constructs `settingsStorage = new OPFSSettingsStorage()` before `worker.ts:457`'s `localModelProviderFactory({ invoke })` call — the settings getter is trivial to wire in.
- `tests/local-model-provider.test.ts` has ~20 call sites of the shape `localModelProviderFactory({ invoke, ... })` / `localModelProviderFactory({ invoke: vi.fn() })`; all need a new required dep added.
- `tests/local-llm-catalog.test.ts:161-190` has a `describe("modelRelativePath", ...)` block asserting the OLD fixed-path behavior — must be rewritten.
- Existing E2E coverage to extend: `tests/e2e/local-model-variant-journey.spec.ts` (per-SoC toggle journey, real committed catalog's `gemma-4-e2b-it` entry which ships a real `google-tensor-g5` variant), `tests/e2e/local-model-settings.spec.ts` (download/cancel/delete/restart-reattach, synthetic `PIDROID_E2E` catalog). Mock infra: `tests/e2e/fixtures/tauri-mock.ts`'s `window.__pidroidLocalModelMock` (`seedListDownloads`, `setDownloadsRoot`, `setDeviceSoc`, `getLastDownloadId`, etc.) and `window.__pidroidTauriCalls` (spy log of every `invoke()` call).

---

### Task 1: Slot-aware storage path + worker-side slot resolution

**Files:**
- Modify: `src/local-llm/catalog.ts:363-372`
- Modify: `src/extensions-default/local-model-provider.ts:111` (imports), `:121-123` (`LocalModelProviderDeps`), `:221-273` (`localModelProviderFactory`/`ensureModelLoaded`)
- Modify: `src/agent/worker.ts:457`
- Modify: `tests/local-llm-catalog.test.ts:161-190`
- Modify: `tests/local-model-provider.test.ts` (every `localModelProviderFactory({...})` call site + the `modelPath` assertion at line 206)
- Test: `tests/local-llm-catalog.test.ts`, `tests/local-model-provider.test.ts`

**Interfaces:**
- Produces: `modelRelativePath(entry: LocalModelEntry, soc: string): string` (was `(entry): string`) — every other task's file-path code depends on this new signature.
- Produces: `LocalModelProviderDeps.getPreferHardwareModels(): boolean` — a new required field every `localModelProviderFactory({...})` call site must supply.

- [ ] **Step 1: Update `modelRelativePath` and its test to the slot-aware signature**

Replace `src/local-llm/catalog.ts:363-372`:

```ts
/** Sanitizes a `ResolvedArtifact.soc` value (`"portable"` or a catalog-authored
 * `"<vendor>-<sku>"` string, see `LocalModelVariant.soc`) into a filesystem-safe
 * path segment. Catalog `soc` values are already `[a-z0-9-]` only
 * (`scripts/pin-local-models.mjs`'s `parseVariant`), so this is defensive
 * belt-and-suspenders, not the real containment guarantee — the native
 * file-downloader plugin independently canonicalizes and rejects any path
 * that resolves outside the downloads root regardless of what this returns. */
function sanitizeSocSegment(soc: string): string {
  const cleaned = soc.toLowerCase().replace(/[^a-z0-9-]/g, "-");
  if (!cleaned) throw new Error(`modelRelativePath: soc "${soc}" sanitized to an empty path segment`);
  return cleaned;
}

/** Composes the on-disk path (relative to the downloader plugin's downloads
 * root) a specific VARIANT of a catalog entry's file lives/will live at:
 * `models/<id>/<soc>/model.litertlm`. `soc` is a `ResolvedArtifact.soc` value
 * (`"portable"` or a vendor/SoC-specific string, see `./select-variant`) —
 * each variant gets its own slot so a device can keep the portable AND a
 * hardware-optimized build downloaded at the same time (see
 * docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md).
 * Before that design this returned one fixed variant-independent path; every
 * caller now resolves the artifact it means via `selectArtifact` first and
 * passes its `soc` here. */
export function modelRelativePath(entry: LocalModelEntry, soc: string): string {
  return `models/${entry.id}/${sanitizeSocSegment(soc)}/model.litertlm`;
}
```

Replace the `describe("modelRelativePath", ...)` block at `tests/local-llm-catalog.test.ts:161-190`:

```ts
describe("modelRelativePath", () => {
  it("nests the path under a soc-specific slot", () => {
    const entry = LOCAL_MODEL_CATALOG.find((e) => e.id === "gemma-4-e2b-it")!;
    expect(modelRelativePath(entry, "portable")).toBe("models/gemma-4-e2b-it/portable/model.litertlm");
    expect(modelRelativePath(entry, "google-tensor-g5")).toBe("models/gemma-4-e2b-it/google-tensor-g5/model.litertlm");
  });

  it("returns the same slot path regardless of fileName or pinning", () => {
    const entry = makePinnedFixture({ id: "some-id", fileName: "some-file.litertlm" });
    expect(modelRelativePath(entry, "portable")).toBe("models/some-id/portable/model.litertlm");
  });

  it("returns the same slot path for an unpinned entry (path is always computable)", () => {
    const entry = makePinnedFixture({
      pinned: false,
      url: null,
      fileName: null,
      sizeBytes: null,
      sha256: null,
      id: "unpinned-id",
    });
    expect(modelRelativePath(entry, "portable")).toBe("models/unpinned-id/portable/model.litertlm");
  });

  it("sanitizes an soc value with characters outside [a-z0-9-]", () => {
    const entry = makePinnedFixture({ id: "some-id" });
    expect(modelRelativePath(entry, "Qualcomm SM8750!")).toBe("models/some-id/qualcomm-sm8750-/model.litertlm");
  });

  it("throws if soc sanitizes to an empty segment", () => {
    const entry = makePinnedFixture({ id: "some-id" });
    expect(() => modelRelativePath(entry, "***")).toThrow(/sanitized to an empty path segment/);
  });

  it("returns a distinct slot path for every entry x portable/each pinned variant's soc", () => {
    for (const entry of LOCAL_MODEL_CATALOG) {
      expect(modelRelativePath(entry, "portable")).toBe(`models/${entry.id}/portable/model.litertlm`);
      for (const variant of entry.variants ?? []) {
        expect(modelRelativePath(entry, variant.soc)).toBe(`models/${entry.id}/${variant.soc}/model.litertlm`);
      }
    }
  });
});
```

- [ ] **Step 2: Run the catalog test to verify it fails, then confirm it fails for the RIGHT reason**

Run: `npx vitest run tests/local-llm-catalog.test.ts`
Expected: FAIL — `modelRelativePath` still takes one argument (old signature), so the new two-argument calls above are a type error surfaced at the vitest/esbuild transform step, and/or the old fixed-path assertions no longer exist. Confirms the test file exercises the change before touching the implementation... actually the implementation edit in Step 1 already changed `catalog.ts` too. Re-run after Step 1's `catalog.ts` edit is in place — this step is really "run once both edits from Step 1 are saved" to confirm they're consistent, since this is a signature migration (test+impl in the same step), not a separate red/green cycle. Expected after saving both: PASS.

- [ ] **Step 3: Worker-side slot resolution — update `LocalModelProviderDeps` and `ensureModelLoaded`**

In `src/extensions-default/local-model-provider.ts`, update the import at line 111 and the deps/factory around lines 121-273.

Replace line 111:

```ts
import { LOCAL_MODEL_CATALOG, isPinned, modelRelativePath, type LocalModelEntry } from "../local-llm/catalog";
```

with:

```ts
import { LOCAL_MODEL_CATALOG, isPinned, modelRelativePath, type LocalModelEntry } from "../local-llm/catalog";
import { selectArtifact, type DeviceSoc } from "../local-llm/select-variant";
```

Replace `LocalModelProviderDeps` (lines 121-123):

```ts
export interface LocalModelProviderDeps {
  invoke: InvokeFn;
  /** Reads the current `preferHardwareAcceleratedModels` app preference
   * synchronously from the worker's own settings storage. The worker is the
   * source of truth for this setting — Pi RPC's
   * `set_prefer_hardware_accelerated_models` handler persists it directly
   * via `OPFSSettingsStorage` (`src/agent/opfs-settings-storage.ts`), which
   * runs INSIDE the worker — so, unlike `setLlmActiveProvider`, no
   * cross-realm mirroring is needed here. */
  getPreferHardwareModels: () => boolean;
}
```

Replace the body of `localModelProviderFactory` from `let resetCurrentSessionLoadedModel...` through the end of `ensureModelLoaded` (lines 229-273) with:

```ts
  let resetCurrentSessionLoadedModel: (() => void) | null = null;

  // Cached once per worker lifetime — device SoC fields never change at
  // runtime (mirrors LocalModelSection.tsx's own boot-time getDeviceSoc()
  // caching). `undefined` = not yet fetched; `null` = fetch attempted and
  // failed (or non-Android) — selectArtifact always falls back to portable
  // in that case, same "never blocks" contract as the UI side.
  let cachedDeviceSoc: DeviceSoc | null | undefined;

  async function resolveDeviceSoc(): Promise<DeviceSoc | null> {
    if (cachedDeviceSoc !== undefined) return cachedDeviceSoc;
    try {
      cachedDeviceSoc = await deps.invoke<DeviceSoc>("plugin:local-llm|get_device_soc");
    } catch {
      cachedDeviceSoc = null;
    }
    return cachedDeviceSoc;
  }

  const extensionFactory: ExtensionFactory = (pi: ExtensionAPI): void => {
    // Which (model id, soc slot) is currently loaded into the native engine,
    // if any — `"<entry.id>:<soc>"`, not just entry.id, since switching
    // between two ALREADY-DOWNLOADED slots for the SAME entry (the new
    // instant-switch case) must still trigger a reload; the Kotlin host's
    // load_model unloads whatever engine was previously loaded, so a scalar
    // "currently loaded key" (not a cache/set) still matches that
    // one-engine-at-a-time reality. Closed over per extension-factory
    // instance (recreated on every /clear|switch|fork) so a fresh worker
    // always reloads on its first generate.
    let loadedModelKey: string | null = null;
    resetCurrentSessionLoadedModel = () => {
      loadedModelKey = null;
    };

    /**
     * Lazily loads `entry`'s CURRENTLY PREFERRED variant into the native
     * engine — only when it isn't already the loaded slot. Resolves the
     * slot the exact same way the UI does: `selectArtifact(entry,
     * deviceSoc, preferHardware)`, reading `preferHardware` fresh from
     * `deps.getPreferHardwareModels()` on every call (not cached) so a
     * toggle made after this session's extension factory was built is
     * always picked up on the next generate. Only ever called for a PINNED
     * entry (checked by the caller); an unpinned entry short-circuits
     * before this is reached.
     */
    async function ensureModelLoaded(entry: LocalModelEntry & { fileName: string }): Promise<void> {
      const preferHardware = deps.getPreferHardwareModels();
      const deviceSoc = await resolveDeviceSoc();
      // Non-null: entry is pinned (guaranteed by the caller), which
      // guarantees selectArtifact's portable fallback.
      const preferred = selectArtifact(entry, deviceSoc, preferHardware)!;
      const modelKey = `${entry.id}:${preferred.soc}`;
      if (loadedModelKey === modelKey) return;
      const { path: downloadsRoot } = await deps.invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
      const modelPath = joinDownloadsPath(downloadsRoot, modelRelativePath(entry, preferred.soc));
      await deps.invoke("plugin:local-llm|load_model", { modelPath, backend: "auto" });
      loadedModelKey = modelKey;
    }
```

Do not touch anything from `function streamSimple(` onward — `streamSimple` already calls `ensureModelLoaded(entry)` with no other changes needed; the snippet above only replaces the file's existing `let resetCurrentSessionLoadedModel...` line through the end of the existing `ensureModelLoaded` function.

- [ ] **Step 4: Wire the new dep in `worker.ts`**

Replace `src/agent/worker.ts:457`:

```ts
  const localModelProvider = localModelProviderFactory({ invoke });
```

with:

```ts
  const localModelProvider = localModelProviderFactory({
    invoke,
    getPreferHardwareModels: () => settingsStorage.getPreferHardwareModels(),
  });
```

(`settingsStorage` is already in scope from `worker.ts:392`.)

- [ ] **Step 5: Mechanically update every `localModelProviderFactory({...})` call in the provider's unit test file**

Run:

```bash
sed -i \
  -E 's/localModelProviderFactory\(\{ invoke([^}]*)\}\)/localModelProviderFactory({ invoke\1, getPreferHardwareModels: () => false })/g' \
  tests/local-model-provider.test.ts
```

Then inspect the diff (`git diff tests/local-model-provider.test.ts`) and confirm every call site now reads `localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })` (or `{ invoke: vi.fn(), getPreferHardwareModels: () => false }` for the one call using `invoke: vi.fn()` directly). Fix by hand any call the regex missed (e.g. one spanning multiple lines).

- [ ] **Step 6: Update the one existing assertion that encodes the old fixed path**

In `tests/local-model-provider.test.ts`, the "streamSimple: lazy-loads the model then generates" test asserts:

```ts
    expect(capturedLoadArgs).toEqual({ modelPath: "/data/downloads/models/fixture-pinned/model.litertlm", backend: "auto" });
```

Change to (the fixture entry has no `variants`, so `selectArtifact` always resolves portable regardless of the preference):

```ts
    expect(capturedLoadArgs).toEqual({ modelPath: "/data/downloads/models/fixture-pinned/portable/model.litertlm", backend: "auto" });
```

- [ ] **Step 7: Run the full provider test suite and confirm it's green**

Run: `npx vitest run tests/local-model-provider.test.ts`
Expected: PASS (all ~20 pre-existing cases, using the sed-added `getPreferHardwareModels: () => false` default — every fixture entry is portable-only so this never changes their behavior).

- [ ] **Step 8: Add new tests proving slot-aware loading and reloading**

Add a new fixture with a variant and two new test cases in `tests/local-model-provider.test.ts`. Add to the `vi.hoisted` block (alongside `PINNED_ENTRY`/`PINNED_ENTRY_B`/`UNPINNED_ENTRY`):

```ts
  const pinnedWithVariant: LocalModelEntry = {
    ...pinned,
    id: "fixture-pinned-variant",
    name: "Fixture Pinned With Variant",
    variants: [
      {
        vendor: "qualcomm",
        soc: "qualcomm-sm8750",
        backends: ["npu"],
        url: "https://huggingface.co/litert-community/Fixture-Pinned/resolve/main/fixture-sm8750.litertlm",
        fileName: "fixture-sm8750.litertlm",
        sizeBytes: 999,
        sha256: "c".repeat(64),
        pinned: true,
      },
    ],
  };
```

and return it alongside the others: `return { PINNED_ENTRY: pinned, PINNED_ENTRY_B: pinnedB, PINNED_ENTRY_WITH_VARIANT: pinnedWithVariant, UNPINNED_ENTRY: unpinned };`, add it to the `vi.mock("../src/local-llm/catalog", ...)` array, and export it from the hoisted destructure at the top (`const { PINNED_ENTRY, PINNED_ENTRY_B, PINNED_ENTRY_WITH_VARIANT, UNPINNED_ENTRY } = vi.hoisted(...)`).

Then add two new `it` blocks inside `describe("localModelProviderFactory", ...)`:

```ts
  it("loads the hardware-variant path when the preference is on and the device SoC matches a pinned variant", async () => {
    const invoke = vi.fn();
    let capturedLoadArgs: any;

    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|get_device_soc") {
        return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
      }
      if (cmd === "plugin:local-llm|load_model") {
        capturedLoadArgs = args;
        return { activeBackend: "npu" };
      }
      if (cmd === "plugin:local-llm|generate") {
        const channel = args.onEvent as Channel<LlmEvent>;
        queueMicrotask(() => channel.onmessage!({ type: "done" }));
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => true })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    await collectEvents(streamSimple(makeModel("fixture-pinned-variant"), emptyContext(), undefined) as any);

    expect(capturedLoadArgs).toEqual({
      modelPath: "/data/downloads/models/fixture-pinned-variant/qualcomm-sm8750/model.litertlm",
      backend: "auto",
    });
  });

  it("reloads when switching slots for the SAME entry (portable -> hardware variant), even though entry.id is unchanged", async () => {
    const invoke = vi.fn();
    let loadCalls = 0;
    let preferHardware = false;

    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|get_device_soc") {
        return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
      }
      if (cmd === "plugin:local-llm|load_model") {
        loadCalls++;
        return { activeBackend: "npu" };
      }
      if (cmd === "plugin:local-llm|generate") {
        const channel = args.onEvent as Channel<LlmEvent>;
        queueMicrotask(() => channel.onmessage!({ type: "done" }));
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => preferHardware })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    await collectEvents(streamSimple(makeModel("fixture-pinned-variant"), emptyContext(), undefined) as any);
    expect(loadCalls).toBe(1);

    preferHardware = true;
    await collectEvents(streamSimple(makeModel("fixture-pinned-variant"), emptyContext(), undefined) as any);
    expect(loadCalls).toBe(2); // reloaded: slot changed from portable to qualcomm-sm8750

    await collectEvents(streamSimple(makeModel("fixture-pinned-variant"), emptyContext(), undefined) as any);
    expect(loadCalls).toBe(2); // same slot again — no reload
  });
```

- [ ] **Step 9: Run the full test file and the repo build**

Run: `npx vitest run tests/local-model-provider.test.ts tests/local-llm-catalog.test.ts && npm run build`
Expected: PASS.

- [ ] **Step 10: Commit**

```bash
git add src/local-llm/catalog.ts src/extensions-default/local-model-provider.ts src/agent/worker.ts tests/local-llm-catalog.test.ts tests/local-model-provider.test.ts
git commit -m "feat(local-llm): slot-aware model path + worker-side variant resolution"
```

---

### Task 2: Orphan classifier pure module

**Files:**
- Create: `src/local-llm/orphan-sweep.ts`
- Test: `tests/local-llm-orphan-sweep.test.ts`

**Interfaces:**
- Consumes: `LocalModelEntry`, `isVariantPinned` (`src/local-llm/catalog.ts`); `DownloadEntry` (`@pidroid/plugin-file-downloader`).
- Produces: `findOrphanedDownloads(downloads, downloadsRoot, catalog): OrphanedSlot[]` and `OrphanedSlot { downloadId: number; id: string | null; soc: string | null }` — consumed by Task 5 (startup sweep wiring).

- [ ] **Step 1: Write the failing tests**

Create `tests/local-llm-orphan-sweep.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { findOrphanedDownloads } from "../src/local-llm/orphan-sweep";
import type { LocalModelEntry } from "../src/local-llm/catalog";
import type { DownloadEntry } from "@pidroid/plugin-file-downloader";

const ROOT = "/mock/downloads-root";

function makeEntry(overrides: Partial<LocalModelEntry> = {}): LocalModelEntry {
  return {
    id: "gemma-4-e2b-it",
    name: "Gemma",
    hfRepo: "litert-community/gemma",
    url: "https://example.com/portable.litertlm",
    fileName: "portable.litertlm",
    sizeBytes: 100,
    sha256: "a".repeat(64),
    pinned: true,
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["cpu"],
    contextWindow: 8192,
    variants: [
      {
        vendor: "google",
        soc: "google-tensor-g5",
        backends: ["npu"],
        url: "https://example.com/tensor.litertlm",
        fileName: "tensor.litertlm",
        sizeBytes: 200,
        sha256: "b".repeat(64),
        pinned: true,
      },
      {
        vendor: "qualcomm",
        soc: "qualcomm-sm8750",
        backends: ["npu"],
        url: null,
        fileName: null,
        sizeBytes: null,
        sha256: null,
        pinned: false, // unpinned — never selectable
      },
    ],
    ...overrides,
  };
}

function row(overrides: Partial<DownloadEntry> = {}): DownloadEntry {
  return { downloadId: 1, status: "complete", bytesDownloaded: 100, totalBytes: 100, absolutePath: null, ...overrides };
}

describe("findOrphanedDownloads", () => {
  it("is not an orphan: the portable slot for an entry still in the catalog", () => {
    const catalog = [makeEntry()];
    const downloads = [row({ downloadId: 1, absolutePath: `${ROOT}/models/gemma-4-e2b-it/portable/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("is not an orphan: a currently-pinned hardware variant's slot", () => {
    const catalog = [makeEntry()];
    const downloads = [row({ downloadId: 1, absolutePath: `${ROOT}/models/gemma-4-e2b-it/google-tensor-g5/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("is an orphan: model id no longer in the catalog", () => {
    const catalog: LocalModelEntry[] = [];
    const downloads = [row({ downloadId: 7, absolutePath: `${ROOT}/models/gemma-4-e2b-it/portable/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([{ downloadId: 7, id: "gemma-4-e2b-it", soc: "portable" }]);
  });

  it("is an orphan: soc slot no longer selectable (variant unpinned) even though the model id remains", () => {
    const catalog = [makeEntry()];
    const downloads = [row({ downloadId: 9, absolutePath: `${ROOT}/models/gemma-4-e2b-it/qualcomm-sm8750/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([{ downloadId: 9, id: "gemma-4-e2b-it", soc: "qualcomm-sm8750" }]);
  });

  it("is an orphan: pre-migration fixed path with no soc segment", () => {
    const catalog = [makeEntry()];
    const downloads = [row({ downloadId: 3, absolutePath: `${ROOT}/models/gemma-4-e2b-it/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([{ downloadId: 3, id: null, soc: null }]);
  });

  it("ignores running/paused/failed rows regardless of path", () => {
    const catalog: LocalModelEntry[] = [];
    const downloads = [
      row({ downloadId: 1, status: "running", absolutePath: null }),
      row({ downloadId: 2, status: "paused", absolutePath: null }),
      row({ downloadId: 3, status: "failed", absolutePath: null }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("ignores a complete row with no absolutePath", () => {
    const catalog: LocalModelEntry[] = [];
    const downloads = [row({ downloadId: 1, status: "complete", absolutePath: null })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });
});
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `npx vitest run tests/local-llm-orphan-sweep.test.ts`
Expected: FAIL with "Cannot find module '../src/local-llm/orphan-sweep'".

- [ ] **Step 3: Implement `src/local-llm/orphan-sweep.ts`**

```ts
/**
 * Pure classifier: given every `listDownloads()` row and the downloads root,
 * decides which COMPLETED rows no longer correspond to any variant slot the
 * current `LOCAL_MODEL_CATALOG` can select. See
 * docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md
 * §5. A row is orphaned when its `absolutePath` doesn't parse into
 * `models/<id>/<soc>/model.litertlm` under the downloads root at all
 * (covers a pre-this-feature fixed-path download, which is missing the soc
 * segment entirely), OR its `id` is no longer in the catalog, OR its `soc`
 * is neither `"portable"` nor a currently-PINNED variant's soc for that
 * entry (covers a specific hardware variant being de-pinned/removed while
 * the model itself stays). Running/paused/failed rows are never flagged —
 * only a "complete" row can be a stale leftover FILE worth reclaiming.
 */
import { isVariantPinned, type LocalModelEntry } from "./catalog";
import type { DownloadEntry } from "@pidroid/plugin-file-downloader";

export interface OrphanedSlot {
  downloadId: number;
  /** Parsed catalog id, or null if the path didn't fit the
   * `models/<id>/<soc>/model.litertlm` shape at all. */
  id: string | null;
  /** Parsed soc segment, or null alongside a null `id`. */
  soc: string | null;
}

function parseModelSlotPath(absolutePath: string, downloadsRoot: string): { id: string; soc: string } | null {
  const rootPrefix = downloadsRoot.endsWith("/") ? downloadsRoot : `${downloadsRoot}/`;
  if (!absolutePath.startsWith(rootPrefix)) return null;
  const relative = absolutePath.slice(rootPrefix.length);
  const parts = relative.split("/");
  if (parts.length !== 4 || parts[0] !== "models" || parts[3] !== "model.litertlm") return null;
  const [, id, soc] = parts;
  if (!id || !soc) return null;
  return { id, soc };
}

export function findOrphanedDownloads(
  downloads: readonly DownloadEntry[],
  downloadsRoot: string,
  catalog: readonly LocalModelEntry[],
): OrphanedSlot[] {
  const orphans: OrphanedSlot[] = [];
  for (const row of downloads) {
    if (row.status !== "complete" || !row.absolutePath) continue;
    const parsed = parseModelSlotPath(row.absolutePath, downloadsRoot);
    if (!parsed) {
      orphans.push({ downloadId: row.downloadId, id: null, soc: null });
      continue;
    }
    const { id, soc } = parsed;
    const entry = catalog.find((e) => e.id === id);
    if (!entry) {
      orphans.push({ downloadId: row.downloadId, id, soc });
      continue;
    }
    const validSocs = new Set<string>(["portable", ...(entry.variants ?? []).filter(isVariantPinned).map((v) => v.soc)]);
    if (!validSocs.has(soc)) {
      orphans.push({ downloadId: row.downloadId, id, soc });
    }
  }
  return orphans;
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `npx vitest run tests/local-llm-orphan-sweep.test.ts`
Expected: PASS (all 7 cases).

- [ ] **Step 5: Run the full unit suite and build**

Run: `npm test && npm run build`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add src/local-llm/orphan-sweep.ts tests/local-llm-orphan-sweep.test.ts
git commit -m "feat(local-llm): pure classifier for downloads no catalog entry can select"
```

---

### Task 3: Per-slot bookkeeping, multi-slot boot reconciliation, and slot-aware toggle in `LocalModelSection.tsx`

This is the core rewrite: every piece of bookkeeping (localStorage keys, `entryStates`) moves from keyed-by-`entry.id` to keyed-by-`(entry.id, soc)`, `boot()` reconciles EVERY candidate slot per entry (not just the currently-preferred one), and the toggle handler's existing `needsRedownload` check — now correctly scoped to the target slot's OWN record — naturally skips the redownload when that slot is already verified. This is what delivers "switch is instant when both variants are downloaded": no separate mechanism is needed once bookkeeping is correctly per-slot, because a slot's on-disk record only ever contains that slot's own sha256.

**Files:**
- Modify: `src/ui/local-model-download-selection.ts` (add `candidateSlots`)
- Modify: `src/ui/LocalModelSection.tsx` (storage-key helpers, `entryStates` keying, `boot()`, `handlePreferHardwareToggle`, and every handler's key usage — full detail below)
- Modify: `tests/e2e/local-model-variant-journey.spec.ts` (new instant-switch case)
- Test: `tests/local-llm-download-selection.test.ts`, `tests/e2e/local-model-variant-journey.spec.ts`

**Interfaces:**
- Consumes: `modelRelativePath(entry, soc)` (Task 1), `selectArtifact`/`DeviceSoc`/`ResolvedArtifact` (`src/local-llm/select-variant.ts`, unchanged).
- Produces: `candidateSlots(entry, deviceSoc): ResolvedArtifact[]` — consumed by Task 4 (per-variant rendering) and Task 5 (orphan sweep's caller doesn't need this, but the boot loop shares it).
- Produces (component-internal, not exported): `slotKey(entryId, soc): string`, and slot-parameterized versions of every `*StorageKey`/`read*`/`write*`/`clear*` helper — consumed by Tasks 4 and 5 within the same file.

- [ ] **Step 1: Write the failing test for `candidateSlots`**

Add to `tests/local-llm-download-selection.test.ts`:

```ts
import { candidateSlots } from "../src/ui/local-model-download-selection";
import type { LocalModelEntry } from "../src/local-llm/catalog";
import type { DeviceSoc } from "../src/local-llm/select-variant";

describe("candidateSlots", () => {
  const entryWithVariant: LocalModelEntry = {
    id: "gemma-4-e2b-it",
    name: "Gemma",
    hfRepo: "litert-community/gemma",
    url: "https://example.com/portable.litertlm",
    fileName: "portable.litertlm",
    sizeBytes: 100,
    sha256: "a".repeat(64),
    pinned: true,
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["cpu"],
    contextWindow: 8192,
    variants: [
      {
        vendor: "google",
        soc: "google-tensor-g5",
        backends: ["npu"],
        url: "https://example.com/tensor.litertlm",
        fileName: "tensor.litertlm",
        sizeBytes: 200,
        sha256: "b".repeat(64),
        pinned: true,
      },
    ],
  };

  it("returns only portable when the device has no matching vendor", () => {
    const soc: DeviceSoc = { socManufacturer: "Apple", socModel: "A18", hardware: null, board: null };
    const slots = candidateSlots(entryWithVariant, soc);
    expect(slots.map((s) => s.soc)).toEqual(["portable"]);
  });

  it("returns only portable when deviceSoc is null", () => {
    expect(candidateSlots(entryWithVariant, null).map((s) => s.soc)).toEqual(["portable"]);
  });

  it("returns both portable and the matching hardware variant", () => {
    const soc: DeviceSoc = { socManufacturer: "Google", socModel: "Tensor G5", hardware: null, board: null };
    const slots = candidateSlots(entryWithVariant, soc);
    expect(slots.map((s) => s.soc)).toEqual(["portable", "google-tensor-g5"]);
  });

  it("returns only portable for an entry with no variants at all", () => {
    const noVariants: LocalModelEntry = { ...entryWithVariant, variants: undefined };
    const soc: DeviceSoc = { socManufacturer: "Google", socModel: "Tensor G5", hardware: null, board: null };
    expect(candidateSlots(noVariants, soc).map((s) => s.soc)).toEqual(["portable"]);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/local-llm-download-selection.test.ts`
Expected: FAIL — `candidateSlots` is not exported yet.

- [ ] **Step 3: Implement `candidateSlots` in `src/ui/local-model-download-selection.ts`**

Add to the top of the file (alongside the existing `ResolvedArtifact` import) and at the end:

```ts
import { selectArtifact, type DeviceSoc, type ResolvedArtifact } from "../local-llm/select-variant";
import type { LocalModelEntry } from "../local-llm/catalog";
```

```ts
/**
 * Every variant slot a device could ever have downloaded for `entry`: the
 * portable build, plus — only when distinct — the one hardware-accelerated
 * build `selectArtifact` would choose with the preference ON. A device only
 * ever resolves to at most these two slots. Independent of the CURRENT
 * `preferHardwareAcceleratedModels` setting value — this lists every slot
 * worth reconciling/tracking, not just the currently-preferred one. See
 * docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md.
 */
export function candidateSlots(entry: LocalModelEntry, deviceSoc: DeviceSoc | null): ResolvedArtifact[] {
  const portable = selectArtifact(entry, deviceSoc, false);
  const hardware = selectArtifact(entry, deviceSoc, true);
  if (!portable || !hardware) return []; // unreachable for a pinned entry — selectArtifact only returns null when unpinned
  return hardware.soc === portable.soc ? [portable] : [portable, hardware];
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/local-llm-download-selection.test.ts`
Expected: PASS (existing `needsRedownload` cases + the 4 new `candidateSlots` cases).

- [ ] **Step 5: Rewrite `LocalModelSection.tsx`'s storage-key helpers to be slot-aware**

Replace `OnDiskRecord` and its helpers (lines 208-259):

```ts
/**
 * "What's actually on disk for THIS SLOT" record — `{ downloadedSha256 }`
 * keyed by `(entry.id, soc)` (UI-only bookkeeping; NEVER the
 * `preferHardwareAcceleratedModels` setting itself, which always goes
 * through the Pi RPC `client` prop). Written once a download for that slot
 * verifies (`verifyDownloadedFile`); read by the toggle handler to decide,
 * via `needsRedownload` (`./local-model-download-selection`), whether the
 * TARGET slot's on-disk build still matches the catalog's currently-pinned
 * hash for it. `soc` no longer needs to be IN the record — it's now part of
 * the key that selects which record to read.
 */
interface OnDiskRecord {
  downloadedSha256: string;
}

function onDiskRecordStorageKey(entryId: string, soc: string): string {
  return `pidroid:localModel:onDisk:${entryId}:${soc}`;
}

function readOnDiskRecord(entryId: string, soc: string): OnDiskRecord | null {
  try {
    const raw = localStorage.getItem(onDiskRecordStorageKey(entryId, soc));
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (parsed && typeof parsed === "object" && typeof (parsed as { downloadedSha256?: unknown }).downloadedSha256 === "string") {
      return parsed as OnDiskRecord;
    }
    return null;
  } catch {
    return null;
  }
}

function writeOnDiskRecord(entryId: string, soc: string, record: OnDiskRecord): void {
  try {
    localStorage.setItem(onDiskRecordStorageKey(entryId, soc), JSON.stringify(record));
  } catch {
    // Best-effort, see writeVerifiedFlag.
  }
}

function clearOnDiskRecord(entryId: string, soc: string): void {
  try {
    localStorage.removeItem(onDiskRecordStorageKey(entryId, soc));
  } catch {
    // Best-effort, see writeVerifiedFlag.
  }
}
```

Replace `activeDownloadStorageKey`/`readActiveDownloadId`/`writeActiveDownloadId`/`clearActiveDownloadId` (lines 277-308) — same doc comment, now taking `soc` because two slots for the same entry can now be mid-download at once:

```ts
function activeDownloadStorageKey(entryId: string, soc: string): string {
  return `pidroid:localModel:activeDownload:${entryId}:${soc}`;
}

function readActiveDownloadId(entryId: string, soc: string): number | null {
  try {
    const raw = localStorage.getItem(activeDownloadStorageKey(entryId, soc));
    if (!raw) return null;
    const parsed = Number(raw);
    return Number.isFinite(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

function writeActiveDownloadId(entryId: string, soc: string, downloadId: number): void {
  try {
    localStorage.setItem(activeDownloadStorageKey(entryId, soc), String(downloadId));
  } catch {
    // Best-effort — a missing mapping just means a future mount can't
    // reattach this in-flight download.
  }
}

function clearActiveDownloadId(entryId: string, soc: string): void {
  try {
    localStorage.removeItem(activeDownloadStorageKey(entryId, soc));
  } catch {
    // Best-effort, see writeActiveDownloadId.
  }
}
```

Leave `verifiedStorageKey`/`readVerifiedAbsolutePath`/`writeVerifiedFlag`/`clearVerifiedFlag` (lines 158-206) UNCHANGED — they're already keyed by `entryId:sha256Hex`, and a sha256 already uniquely identifies one variant's content, so no `soc` segment is needed there.

Add a `slotKey` helper right after the imports (near line 60, alongside the `needsRedownload` import):

```ts
import { needsRedownload, candidateSlots } from "./local-model-download-selection";
```

```ts
/** Composes the `entryStates` / render key for one variant slot of one
 * catalog entry. Two slots (portable + a hardware variant) can now be
 * tracked independently for the same entry, so `entry.id` alone is no
 * longer a unique key. */
function slotKey(entryId: string, soc: string): string {
  return `${entryId}:${soc}`;
}
```

- [ ] **Step 6: Rewrite every function that used `entry.id` as a bookkeeping key to use `slotKey(entry.id, preferred.soc)` / pass `soc` through to the storage helpers**

`verifyDownloadedFile` (lines 401-444) — replace the body from `try {` through the end:

```ts
  async function verifyDownloadedFile(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    downloadId: number,
    absolutePath: string,
    isRedownload = false,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    try {
      const { hex } = await sha256(absolutePath);
      if (hex.toLowerCase() === preferred.sha256.toLowerCase()) {
        writeVerifiedFlag(entry.id, preferred.sha256, absolutePath);
        writeOnDiskRecord(entry.id, preferred.soc, { downloadedSha256: preferred.sha256 });
        if (isRedownload) {
          try {
            await unloadModel();
          } catch {
            // Best-effort — see local-model-provider.ts's `ensureModelLoaded`
            // doc comment for the residual staleness risk if this native
            // call itself fails silently on the Kotlin side. The file swap
            // already succeeded regardless, so the entry still goes ready.
          }
        }
        setEntryStates((prev) => ({ ...prev, [key]: { status: "ready", downloadId, absolutePath } }));
      } else {
        // No verified-flag key exists yet for `preferred.sha256` (never
        // written on a mismatch), but a stale on-disk record from a PRIOR
        // successful download of THIS SLOT could still be sitting here —
        // drop it so a corrupt overwrite never leaves `needsRedownload`
        // comparing against bookkeeping for a file that no longer exists.
        clearOnDiskRecord(entry.id, preferred.soc);
        try {
          await removeDownload(downloadId);
        } catch {
          // Best-effort cleanup — still revert the UI state below either way.
        }
        setEntryStates((prev) => ({ ...prev, [key]: { status: "idle", notice: "Corrupt download, retry" } }));
      }
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { status: "idle", notice: `Verification failed: ${err instanceof Error ? err.message : String(err)}` },
      }));
    }
  }
```

`handleDownloadEvent` (lines 461-503) — replace the body:

```ts
  function handleDownloadEvent(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    event: DownloadEvent,
    previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
  ): void {
    const key = slotKey(entry.id, preferred.soc);
    if (event.status === "running" || event.status === "paused") {
      setEntryStates((prev) => ({
        ...prev,
        [key]: {
          status: "downloading",
          downloadId: event.downloadId,
          bytesDownloaded: event.bytesDownloaded,
          totalBytes: event.totalBytes,
        },
      }));
    } else if (event.status === "complete") {
      clearActiveDownloadId(entry.id, preferred.soc);
      if (!event.absolutePath) {
        setEntryStates((prev) => ({ ...prev, [key]: { status: "idle", notice: "Download completed without a file path" } }));
        return;
      }
      setEntryStates((prev) => ({ ...prev, [key]: { status: "verifying", downloadId: event.downloadId } }));
      void verifyDownloadedFile(entry, preferred, event.downloadId, event.absolutePath, previousReadyState !== undefined);
    } else if (event.status === "failed") {
      clearActiveDownloadId(entry.id, preferred.soc);
      const notice = event.reason ? `Download failed: ${event.reason}` : "Download failed";
      setEntryStates((prev) => ({ ...prev, [key]: previousReadyState ? { ...previousReadyState, notice } : { status: "idle", notice } }));
    }
  }
```

`resolveCompletedState` (lines 505-528) — only the `readOnDiskRecord` call changes:

```ts
  function resolveCompletedState(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    downloadId: number,
    absolutePath: string,
  ): EntryRuntimeState {
    const onDiskRecord = readOnDiskRecord(entry.id, preferred.soc);
    const verifiedAgainstSha256 = onDiskRecord?.downloadedSha256 ?? preferred.sha256;
    const verifiedPath = readVerifiedAbsolutePath(entry.id, verifiedAgainstSha256);
    if (verifiedPath === absolutePath) {
      return { status: "ready", downloadId, absolutePath };
    }
    void verifyDownloadedFile(entry, preferred, downloadId, absolutePath);
    return { status: "verifying", downloadId };
  }
```

`startEntryDownload` (lines 726-770) — replace the body:

```ts
  async function startEntryDownload(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, bytesDownloaded: 0, totalBytes: preferred.sizeBytes },
    }));
    try {
      const headers = entry.requiresHfToken && hfToken ? { Authorization: `Bearer ${hfToken}` } : undefined;
      const { downloadId } = await startDownload(
        { url: preferred.url, relativePath: modelRelativePath(entry, preferred.soc), headers, allowMetered: false },
        (event) => handleDownloadEvent(entry, preferred, event, previousReadyState),
      );
      writeActiveDownloadId(entry.id, preferred.soc, downloadId);
      setEntryStates((prev) => {
        const cur = prev[key];
        if (cur && cur.status === "downloading" && cur.downloadId === PENDING_DOWNLOAD_ID) {
          return { ...prev, [key]: { ...cur, downloadId } };
        }
        return prev;
      });
    } catch (err) {
      const message = `Failed to start download: ${err instanceof Error ? err.message : String(err)}`;
      setEntryStates((prev) => ({ ...prev, [key]: previousReadyState ? { ...previousReadyState, notice: message } : { status: "idle", notice: message } }));
    }
  }
```

`redownloadEntry` (lines 806-810):

```ts
  async function redownloadEntry(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const current = entryStates[slotKey(entry.id, preferred.soc)];
    if (!current || current.status !== "ready") return;
    await startEntryDownload(entry, preferred, current);
  }
```

`handlePreferHardwareToggle` (lines 818-840) — only the `readOnDiskRecord` call changes:

```ts
  async function handlePreferHardwareToggle(next: boolean): Promise<void> {
    setPreferHardwareBusy(true);
    setHwToggleStatus("");
    try {
      await client?.setPreferHardwareAcceleratedModels(next);
    } catch (err) {
      setPreferHardwareBusy(false);
      setHwToggleStatus(`Failed to save: ${err instanceof Error ? err.message : String(err)}`);
      return;
    }
    setPreferHardware(next);

    for (const entry of LOCAL_MODEL_CATALOG) {
      if (!isPinned(entry)) continue;
      const preferred = selectArtifact(entry, deviceSoc, next);
      if (!preferred) continue;
      const onDiskRecord = readOnDiskRecord(entry.id, preferred.soc);
      if (!needsRedownload(onDiskRecord, preferred)) continue; // already downloaded+verified for this exact slot — instant switch, no redownload
      await redownloadEntry(entry, preferred);
    }

    setPreferHardwareBusy(false);
  }
```

`handleCancel` and `handleDelete` (lines 842-889) both gain a `preferred: ResolvedArtifact` parameter (their single call sites in the render, updated in Step 8 below, already have `preferredForDisplay` in scope):

```ts
  async function handleCancel(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (!current || current.status !== "downloading" || current.downloadId === PENDING_DOWNLOAD_ID) return;
    try {
      await cancelDownload(current.downloadId);
    } catch (err) {
      setEntryStates((prev) => ({ ...prev, [key]: { ...current, notice: `Cancel failed: ${err instanceof Error ? err.message : String(err)}` } }));
      return;
    }
    clearActiveDownloadId(entry.id, preferred.soc);
    setEntryStates((prev) => ({ ...prev, [key]: IDLE_STATE }));
  }

  async function handleDelete(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (!current || current.status !== "ready") return;
    try {
      await removeDownload(current.downloadId);
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { status: "ready", downloadId: current.downloadId, absolutePath: current.absolutePath, notice: `Delete failed: ${err instanceof Error ? err.message : String(err)}` },
      }));
      return;
    }
    const onDiskRecord = readOnDiskRecord(entry.id, preferred.soc);
    if (onDiskRecord) clearVerifiedFlag(entry.id, onDiskRecord.downloadedSha256);
    clearOnDiskRecord(entry.id, preferred.soc);
    clearActiveDownloadId(entry.id, preferred.soc);
    setEntryStates((prev) => ({ ...prev, [key]: IDLE_STATE }));
  }
```

- [ ] **Step 7: Rewrite `boot()`'s reconciliation loop to iterate every candidate slot per entry**

Replace the `const nextStates: Record<string, EntryRuntimeState> = {};` loop body inside `boot()` (lines 591-677) — everything from `for (const entry of LOCAL_MODEL_CATALOG) {` through its closing `}`:

```ts
      const nextStates: Record<string, EntryRuntimeState> = {};
      for (const entry of LOCAL_MODEL_CATALOG) {
        if (!isPinned(entry)) continue;
        for (const preferred of candidateSlots(entry, deviceSocValue)) {
          const key = slotKey(entry.id, preferred.soc);

          const activeId = readActiveDownloadId(entry.id, preferred.soc);
          if (activeId !== null) {
            const row = downloads.find((d) => d.downloadId === activeId);
            if (!row) {
              clearActiveDownloadId(entry.id, preferred.soc);
            } else if (row.status === "running" || row.status === "paused") {
              nextStates[key] = { status: "downloading", downloadId: row.downloadId, bytesDownloaded: row.bytesDownloaded, totalBytes: row.totalBytes };
              watchDownload(row.downloadId, (event) => {
                if (cancelled) return;
                handleDownloadEvent(entry, preferred, event);
              }).catch(() => {
                // Best-effort re-attach — see original doc comment.
              });
              continue;
            } else if (row.status === "failed") {
              clearActiveDownloadId(entry.id, preferred.soc);
              nextStates[key] = { status: "idle", notice: "Download failed" };
              continue;
            } else if (row.status === "complete" && row.absolutePath) {
              clearActiveDownloadId(entry.id, preferred.soc);
              nextStates[key] = resolveCompletedState(entry, preferred, row.downloadId, row.absolutePath);
              continue;
            }
          }

          if (!nextStates[key]) {
            const expectedPath = root ? joinDownloadsPath(root, modelRelativePath(entry, preferred.soc)) : null;
            const matches = expectedPath ? downloads.filter((d) => d.status === "complete" && d.absolutePath === expectedPath) : [];
            const match = matches.length > 0 ? matches.reduce((latest, d) => (d.downloadId > latest.downloadId ? d : latest)) : undefined;
            if (match && match.absolutePath) {
              nextStates[key] = resolveCompletedState(entry, preferred, match.downloadId, match.absolutePath);
            }
          }
        }
      }
```

This is a direct per-slot generalization of the original loop (same reattach-by-id primary path, same absolutePath-fallback secondary path, same "highest downloadId wins" tie-break, same comments apply) — just nested one level under `for (const preferred of candidateSlots(entry, deviceSocValue))`.

- [ ] **Step 8: Update the render block's key lookups and handler calls (still single-row — Task 4 adds the second row)**

In the render map (around lines 993-1084), the existing single-row block already computes `preferredForDisplay = resolvePreferred(entry)!`. Update:

```ts
        const state = entryStates[slotKey(entry.id, preferredForDisplay.soc)] ?? IDLE_STATE;
        const expectedPath = downloadsRoot ? joinDownloadsPath(downloadsRoot, modelRelativePath(entry, preferredForDisplay.soc)) : null;
```

(replacing the current `entryStates[entry.id]` / `modelRelativePath(entry)` lines), and update the three `onClick` handlers in that block:

```tsx
                  onClick={() => void handleDownload(entry)}
```
stays unchanged (handleDownload's signature didn't change — it resolves `preferred` internally).

```tsx
                <button type="button" data-testid={`local-model-cancel-${entry.id}`} onClick={() => void handleCancel(entry, preferredForDisplay)}>
```

```tsx
                <button type="button" data-testid={`local-model-delete-${entry.id}`} onClick={() => void handleDelete(entry, preferredForDisplay)}>
```

- [ ] **Step 9: Run the full unit suite and build**

Run: `npm test && npm run build`
Expected: PASS.

- [ ] **Step 10: Add the E2E proof that a second toggle doesn't redownload**

Add to `tests/e2e/local-model-variant-journey.spec.ts`, inside the existing `describe` block, after the current toggle test:

```ts
  test("switching back to a previously-downloaded variant is instant — no second download", async ({ page }) => {
    await seedDeviceSoc(page, PIXEL_SOC);
    await openLocalModelSettings(page);

    // Download portable first (setting starts OFF).
    await page.getByTestId(`local-model-download-${GEMMA_ID}`).click();
    await page.evaluate((id) => {
      const downloadId = window.__pidroidLocalModelMock.getLastDownloadId();
      window.__pidroidLocalModelMock.setSha256(`/mock/downloads-root/models/${id}/portable/model.litertlm`, "0".repeat(64));
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/portable/model.litertlm`,
      });
    }, GEMMA_ID);
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}`)).toBeVisible({ timeout: 5_000 });

    // Toggle ON and download the Tensor variant too.
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).toBeChecked({ timeout: 5_000 });
    await page.getByTestId(`local-model-download-${GEMMA_ID}`).click();
    await page.evaluate((id) => {
      const downloadId = window.__pidroidLocalModelMock.getLastDownloadId();
      window.__pidroidLocalModelMock.setSha256(`/mock/downloads-root/models/${id}/google-tensor-g5/model.litertlm`, "1".repeat(64));
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/google-tensor-g5/model.litertlm`,
      });
    }, GEMMA_ID);
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}`)).toBeVisible({ timeout: 5_000 });

    const callsBeforeSwitch = await page.evaluate(
      () => (window.__pidroidTauriCalls as { cmd: string }[]).filter((c) => c.cmd === "plugin:file-downloader|start_download").length,
    );

    // Toggle OFF: back to portable, which is ALREADY downloaded+verified —
    // must not start a third download.
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).not.toBeChecked({ timeout: 5_000 });
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}`)).toBeVisible({ timeout: 5_000 });

    const callsAfterSwitch = await page.evaluate(
      () => (window.__pidroidTauriCalls as { cmd: string }[]).filter((c) => c.cmd === "plugin:file-downloader|start_download").length,
    );
    expect(callsAfterSwitch).toBe(callsBeforeSwitch);
  });
```

Note: `getGemma`'s sha256 values need to match what `catalog-data.json` actually pins for the real `gemma-4-e2b-it` entry's portable/`google-tensor-g5` hashes — if the mock's `setSha256` calls above use fabricated hashes that don't match the real committed catalog's `sha256`/variant `sha256`, `verifyDownloadedFile` will treat them as corrupt. Before finalizing this step, read the real values from `src/local-llm/catalog-data.json`'s `gemma-4-e2b-it` record (top-level `sha256` for portable, `variants[].sha256` for `google-tensor-g5`) and use those exact hex strings in place of `"0".repeat(64)`/`"1".repeat(64)` above.

- [ ] **Step 11: Run the new E2E test**

Run: `npx playwright test tests/e2e/local-model-variant-journey.spec.ts` (install Chromium first if needed — see AGENTS.md's `test:e2e` command notes).
Expected: PASS, including the new "instant switch" case.

- [ ] **Step 12: Commit**

```bash
git add src/ui/local-model-download-selection.ts src/ui/LocalModelSection.tsx tests/local-llm-download-selection.test.ts tests/e2e/local-model-variant-journey.spec.ts
git commit -m "feat(local-llm): per-slot bookkeeping so both variants can coexist and toggling is instant"
```

---

### Task 4: Per-variant rendering and per-slot manual delete

**Files:**
- Modify: `src/ui/LocalModelSection.tsx` (render map — lines 993-1084 after Task 3's edits)
- Modify: `tests/e2e/local-model-variant-journey.spec.ts` (per-variant delete case)

**Interfaces:**
- Consumes: `candidateSlots` (Task 3), `slotKey`/`handleDelete`/`handleCancel`/`handleDownload` (Task 3, now slot-parameterized where relevant).

- [ ] **Step 1: Delete `handleDownload`, now redundant**

Each slot's Download button (Step 2 below) calls `startEntryDownload(entry, slot)` directly with its OWN slot's artifact — not `resolvePreferred(entry)`, which only resolves the currently-toggled preference and would download the wrong slot if the user clicks the non-preferred row's Download button. `handleDownload`'s HF-token guard is already enforced by the button's `disabled={hfTokenMissing}` attribute (same as before). Delete the `handleDownload` function entirely (as left by Task 3 — Task 3 did not modify it, so it is still at its original position, unchanged, calling `resolvePreferred`/`startEntryDownload`). Leaving it in place would be unused dead code once Step 2 lands (this project builds with `noUnusedLocals`/`noUnusedParameters` on — an unused function fails `npm run build`).

- [ ] **Step 2: Replace the single-row render block with a per-slot map**

Replace the `{LOCAL_MODEL_CATALOG.map((entry) => { ... })}` block's pinned-entry branch (everything from `const state = entryStates[...]` through the closing `return (...)` for one entry, as left by Task 3) with a nested map over `candidateSlots`:

```tsx
      {LOCAL_MODEL_CATALOG.map((entry) => {
        if (!isPinned(entry)) {
          return (
            <div className="settings-row" key={entry.id} data-testid={`local-model-row-${entry.id}`}>
              <label>{entry.name}</label>
              <span className="settings-hint">Not yet available (catalog entry not pinned)</span>
            </div>
          );
        }

        const hfTokenMissing = entry.requiresHfToken && !hfToken;
        const slots = candidateSlots(entry, deviceSoc);
        const preferredForDisplay = resolvePreferred(entry)!;

        return (
          <div key={entry.id} data-testid={`local-model-row-${entry.id}`}>
            {slots.map((slot) => {
              const key = slotKey(entry.id, slot.soc);
              const state = entryStates[key] ?? IDLE_STATE;
              const expectedPath = downloadsRoot ? joinDownloadsPath(downloadsRoot, modelRelativePath(entry, slot.soc)) : null;
              const isActive =
                state.status === "ready" && llmStatus?.loaded === true && expectedPath !== null && llmStatus?.modelPath === expectedPath;
              const isCurrentlyPreferred = slot.soc === preferredForDisplay.soc;
              const testIdSuffix = `${entry.id}-${slot.soc}`;

              return (
                <div className="settings-row" key={slot.soc} data-testid={`local-model-variant-row-${testIdSuffix}`}>
                  <label>
                    {entry.name}
                    {slots.length > 1 ? ` — ${formatSocBuildLabel(slot.soc)}` : ""}
                  </label>
                  {(slots.length === 1 || isCurrentlyPreferred) && (
                    <span className="settings-hint" data-testid={`model-build-${entry.id}`}>
                      {formatSocBuildLabel(preferredForDisplay.soc)}
                    </span>
                  )}

                  {state.status === "idle" && (
                    <>
                      <button
                        type="button"
                        data-testid={`local-model-download-${testIdSuffix}`}
                        disabled={hfTokenMissing}
                        title={hfTokenMissing ? "Hugging Face token required" : undefined}
                        onClick={() => void startEntryDownload(entry, slot)}
                      >
                        Download
                      </button>
                      <span className="settings-hint">
                        {formatBytes(slot.sizeBytes)} — requires Wi-Fi/unmetered network
                        {hfTokenMissing ? " · Hugging Face token required" : ""}
                      </span>
                    </>
                  )}

                  {state.status === "downloading" && (
                    <>
                      <progress data-testid={`local-model-progress-${testIdSuffix}`} value={state.bytesDownloaded} max={state.totalBytes || 1} />
                      <span className="settings-hint">
                        {formatBytes(state.bytesDownloaded)} / {formatBytes(state.totalBytes)}
                      </span>
                      {state.downloadId !== PENDING_DOWNLOAD_ID && (
                        <button type="button" data-testid={`local-model-cancel-${testIdSuffix}`} onClick={() => void handleCancel(entry, slot)}>
                          Cancel
                        </button>
                      )}
                    </>
                  )}

                  {state.status === "verifying" && <span className="settings-hint">Verifying…</span>}

                  {state.status === "ready" && (
                    <>
                      <button type="button" data-testid={`local-model-delete-${testIdSuffix}`} onClick={() => void handleDelete(entry, slot)}>
                        Delete
                      </button>
                      {isActive && llmStatus?.activeBackend && (
                        <span className="settings-hint" data-testid={`local-model-badge-${testIdSuffix}`}>
                          Active backend: {llmStatus.activeBackend}
                          {llmStatus.supportsSpeculativeDecoding ? " · MTP" : ""}
                        </span>
                      )}
                    </>
                  )}

                  {state.notice && (
                    <span className="settings-hint" data-testid={`local-model-notice-${testIdSuffix}`}>
                      {state.notice}
                    </span>
                  )}
                </div>
              );
            })}
          </div>
        );
      })}
```

Note the `data-testid` migration: existing tests reference `local-model-download-${entry.id}` / `local-model-cancel-${entry.id}` / `local-model-delete-${entry.id}` / `local-model-progress-${entry.id}` / `local-model-notice-${entry.id}` / `local-model-badge-${entry.id}` (no soc suffix). Every pre-existing E2E spec that references these IDs (`tests/e2e/local-model-settings.spec.ts`, `tests/e2e/local-model-journey.spec.ts`, the per-SoC parts of `tests/e2e/local-model-variant-journey.spec.ts`) exercises catalog fixtures with NO variants (`slots.length === 1` in every one of those specs' fixtures — confirm this against each spec's catalog fixture before proceeding), so for those specs `testIdSuffix` is always `${entry.id}-portable`, which does NOT match the old `${entry.id}` test id. **Every one of these pre-existing specs' test-id references must be updated to the new `${entry.id}-portable` suffix as part of this task** — grep each of the three spec files above for `local-model-(download|cancel|delete|progress|notice|badge)-\$\{` (or the equivalent hardcoded id strings) and append `-portable` to the interpolated id in each. Run each spec after updating and confirm PASS before moving on — do this file by file so a mistake in one doesn't mask a mistake in another.

- [ ] **Step 3: Run the full E2E suite for local-model specs**

Run: `npx playwright test tests/e2e/local-model-settings.spec.ts tests/e2e/local-model-journey.spec.ts tests/e2e/local-model-variant-journey.spec.ts tests/e2e/local-model-session-journey.spec.ts`
Expected: PASS. Fix any remaining un-migrated test-id reference surfaced by a failure.

- [ ] **Step 4: Add the per-variant delete E2E case**

Add to `tests/e2e/local-model-variant-journey.spec.ts`:

```ts
  test("each variant has its own delete control — deleting one leaves the other ready", async ({ page }) => {
    await seedDeviceSoc(page, PIXEL_SOC);
    await openLocalModelSettings(page);
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).toBeChecked({ timeout: 5_000 });

    // Download portable.
    await page.getByTestId(`local-model-download-${GEMMA_ID}-portable`).click();
    await page.evaluate((id) => {
      const downloadId = window.__pidroidLocalModelMock.getLastDownloadId();
      window.__pidroidLocalModelMock.setSha256(`/mock/downloads-root/models/${id}/portable/model.litertlm`, "0".repeat(64));
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/portable/model.litertlm`,
      });
    }, GEMMA_ID);
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-portable`)).toBeVisible({ timeout: 5_000 });

    // Download the Tensor variant.
    await page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`).click();
    await page.evaluate((id) => {
      const downloadId = window.__pidroidLocalModelMock.getLastDownloadId();
      window.__pidroidLocalModelMock.setSha256(`/mock/downloads-root/models/${id}/google-tensor-g5/model.litertlm`, "1".repeat(64));
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/google-tensor-g5/model.litertlm`,
      });
    }, GEMMA_ID);
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });

    // Delete only the Tensor variant.
    await page.getByTestId(`local-model-delete-${GEMMA_ID}-google-tensor-g5`).click();
    await expect(page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });

    // Portable is untouched.
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-portable`)).toBeVisible();
  });
```

(Fill in the real committed `sha256` values as noted in Task 3 Step 10.)

- [ ] **Step 5: Run it**

Run: `npx playwright test tests/e2e/local-model-variant-journey.spec.ts`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add src/ui/LocalModelSection.tsx tests/e2e/
git commit -m "feat(local-llm): render each downloaded variant as its own row with its own delete control"
```

---

### Task 5: Startup orphan-sweep wiring

**Files:**
- Modify: `src/ui/LocalModelSection.tsx` (`boot()`, after Task 3/4's edits)
- Modify: `tests/e2e/local-model-variant-journey.spec.ts` (orphan-sweep case)

**Interfaces:**
- Consumes: `findOrphanedDownloads` (Task 2).

- [ ] **Step 1: Wire the sweep into `boot()`**

In `boot()`, after the `nextStates` loop (Task 3 Step 7) finishes and its `setEntryStates` call has been made, and before the closing `getLocalLlmStatus()` block, add:

```ts
      // Startup orphan sweep (spec §5): remove any COMPLETED download whose
      // (id, soc) no longer corresponds to anything LOCAL_MODEL_CATALOG can
      // select — a model removed from the catalog entirely, a specific
      // hardware variant de-pinned/removed, or a pre-migration fixed-path
      // download. Best-effort and non-blocking: a failed removal is logged
      // and simply retried on the next mount (the row stays classified as
      // orphaned), never blocks rendering the rest of the model list.
      if (root) {
        const orphans = findOrphanedDownloads(downloads, root, LOCAL_MODEL_CATALOG);
        for (const orphan of orphans) {
          try {
            await removeDownload(orphan.downloadId);
          } catch (err) {
            console.warn("[pidroid] orphan-sweep: failed to remove download", orphan.downloadId, err);
            continue;
          }
          if (orphan.id && orphan.soc) {
            clearOnDiskRecord(orphan.id, orphan.soc);
            clearActiveDownloadId(orphan.id, orphan.soc);
          }
        }
      }
```

Add the import at the top of the file:

```ts
import { findOrphanedDownloads } from "../local-llm/orphan-sweep";
```

- [ ] **Step 2: Run the unit suite and build**

Run: `npm test && npm run build`
Expected: PASS.

- [ ] **Step 3: Add the E2E orphan-sweep case**

Add to `tests/e2e/local-model-variant-journey.spec.ts`:

```ts
  test("startup sweep removes a download whose catalog entry no longer exists", async ({ page }) => {
    await page.addInitScript(() => {
      window.__pidroidLocalModelMock.seedListDownloads([
        {
          downloadId: 4242,
          status: "complete",
          bytesDownloaded: 1,
          totalBytes: 1,
          absolutePath: "/mock/downloads-root/models/some-removed-model/portable/model.litertlm",
        },
      ]);
    });
    await openLocalModelSettings(page);

    await expect
      .poll(async () =>
        page.evaluate(() => (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).some(
          (c) => c.cmd === "plugin:file-downloader|remove_download" && c.args.downloadId === 4242,
        )),
        { timeout: 5_000 },
      )
      .toBe(true);
  });

  test("startup sweep removes a pre-migration fixed-path download (no soc segment)", async ({ page }) => {
    await page.addInitScript((id) => {
      window.__pidroidLocalModelMock.seedListDownloads([
        {
          downloadId: 4243,
          status: "complete",
          bytesDownloaded: 1,
          totalBytes: 1,
          absolutePath: `/mock/downloads-root/models/${id}/model.litertlm`,
        },
      ]);
    }, GEMMA_ID);
    await openLocalModelSettings(page);

    await expect
      .poll(async () =>
        page.evaluate(() => (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).some(
          (c) => c.cmd === "plugin:file-downloader|remove_download" && c.args.downloadId === 4243,
        )),
        { timeout: 5_000 },
      )
      .toBe(true);
  });
```

Note: `seedListDownloads`'s downloads-root must match `openLocalModelSettings`'s implicit default (`/mock/downloads-root`, per `tauri-mock.ts`'s `mockDownloadsRoot` default) — confirm this against the fixture before running; if the default differs, call `window.__pidroidLocalModelMock.setDownloadsRoot(...)` in the same `addInitScript` to match.

- [ ] **Step 4: Run it**

Run: `npx playwright test tests/e2e/local-model-variant-journey.spec.ts`
Expected: PASS (all cases, including the two new orphan-sweep ones).

- [ ] **Step 5: Commit**

```bash
git add src/ui/LocalModelSection.tsx tests/e2e/local-model-variant-journey.spec.ts
git commit -m "feat(local-llm): sweep downloads no catalog entry can select on startup"
```

---

### Task 6: Docs update + Android verification

**Files:**
- Modify: `docs/architecture/local-llm.md` ("Model storage path" section, ~lines 340-355 per Task 1's design-doc citation)
- Test: `tests/android/local-llm.spec.ts` or a targeted subset

**Interfaces:**
- None — documentation and verification only.

- [ ] **Step 1: Update `docs/architecture/local-llm.md`'s storage-path section**

Read the current "Model storage path" section (around lines 340-355) and rewrite it to describe the new `models/<id>/<soc>/model.litertlm` slot-per-variant layout in place of the old fixed `models/<id>/model.litertlm` description — state plainly that a device may have both a `portable` and one hardware-variant slot downloaded simultaneously for the same model id, cross-reference `docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md`, and note the worker resolves which slot to load via `selectArtifact` + `LocalModelProviderDeps.getPreferHardwareModels()` rather than a single hardcoded path.

- [ ] **Step 2: Commit the docs change**

```bash
git add docs/architecture/local-llm.md
git commit -m "docs(local-llm): describe the per-variant slot storage layout"
```

- [ ] **Step 3: Android emulator verification (mandatory — this plan touches `src/agent/**`-adjacent worker code and real Tauri IPC via `local-model-provider.ts`)**

Per `AGENTS.md`: check `$HOME/Android/Sdk/platform-tools/adb devices`; if empty, start an emulator (`emulator -list-avds` then `emulator -avd <name> -no-snapshot-load &` then `adb wait-for-device`). If the toolchain itself is missing, install it per AGENTS.md's "Toolchain missing?" section (`npm install`, `bash scripts/setup-android-env.sh --with-playwright`, `source scripts/android-env.sh`, `npm run android:init`) — do not report BLOCKED for a missing toolchain, only for a genuinely unavailable emulator (no KVM).

Run: `npx vitest run --config vitest.android.config.ts tests/android/local-llm.spec.ts`
Expected: PASS — this file already exercises `get_device_soc` + `load_model` on a real device; it should continue passing since `local-model-provider.ts`'s public behavior (register provider, load-then-generate) is unchanged, only its internal path resolution is now slot-aware. If any assertion in this file hardcodes the OLD fixed model path, update it to the new `models/<id>/<soc>/model.litertlm` shape the same way Task 1 Step 6 did for the unit test.

- [ ] **Step 4: Full local suite sanity pass**

Run: `npm test && npm run build`
Expected: PASS.

- [ ] **Step 5: Push the branch**

```bash
git push -u origin claude/model-build-caching-xl9j6p
```

---

## Self-review notes (from the plan-writing pass)

- **Spec coverage:** §1 storage layout → Task 1. §2 instant switch + worker slot resolution → Task 1 (worker) + Task 3 (UI). §3 per-variant delete → Task 4. §4 startup sweep → Tasks 2 + 5. §5 testing tiers → each task's own unit/E2E steps + Task 6's Android pass. Rollout's "existing single-slot downloads become orphans and get swept" → covered by Task 5's second E2E case (pre-migration fixed-path download).
- **Type consistency:** `modelRelativePath(entry, soc)` (Task 1) is the one signature every later task calls identically. `OnDiskRecord` is `{ downloadedSha256 }` everywhere after Task 3 (the old `{ downloadedSha256, soc }` shape is fully retired, not left dangling anywhere). `slotKey`/`candidateSlots` names and shapes are identical between their Task 3 definition and every later task's usage. `findOrphanedDownloads`/`OrphanedSlot` names and shapes are identical between Task 2's definition and Task 5's usage.
- **Known follow-up risk flagged for the implementer:** Task 4 Step 1 depends on grepping and updating test-id references across three other spec files whose exact current content wasn't re-verified line-by-line during planning (only `local-model-settings.spec.ts`'s delete test-id was spot-checked) — the step explicitly calls this out and requires running each spec after updating rather than assuming the grep is exhaustive.
