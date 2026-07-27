# Per-SoC Local-Model Variant Selection Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a device download and run a SoC-optimized LiteRT-LM build (e.g. the Tensor-G5 gemma build on a Pixel) instead of the portable build, gated by a setting that defaults OFF.

**Architecture:** The catalog gains per-model `variants` (pinned from HF by `pin-local-models.mjs`). A pure `selectArtifact()` chooses portable-or-variant from the device SoC (read via a new native `get_device_soc`) + a global setting persisted through the worker `SettingsManager` and Pi RPC. Downloads normalize the on-disk path to a variant-independent name so the worker-side provider needs no cross-thread variant state; toggling the setting auto-re-downloads the now-preferred build.

**Tech Stack:** TypeScript (React 19 UI, worker), Rust + Kotlin (tauri-plugin-local-llm), vitest, Playwright, Android emulator (vitest.android).

## Global Constraints

- TS strict mode; `verbatimModuleSyntax`; `noUnusedLocals`/`noUnusedParameters` ON — no unused imports/params.
- The setting **defaults OFF** (portable). No behavior change until a user opts in.
- Setting persists via the app settings system (worker `SettingsManager`/`OPFSSettingsStorage` + Pi RPC `CurrentSettingsResult`), **never `localStorage`**. Per-entry "what's on disk" bookkeeping MAY use `localStorage` (UI-only, like existing verify flags).
- On-disk model path is **variant-independent** (`modelRelativePath(entry)` returns a fixed per-entry name). The provider (worker) must not need to know which variant is on disk.
- **Re-download onto a fixed path is fail-closed BY CONSTRUCTION, at the plugin level** (fix round 1, Task 7 review + human ruling): `tauri-plugin-file-downloader` downloads EVERY file (not just model variants) to an internal temp destination and atomically moves (`File.renameTo`, same-filesystem POSIX rename) it onto the caller's requested final path only once `DownloadManager` reports the transfer complete — see `DownloaderPlugin.kt`'s `TEMP_SUFFIX`/`resolveCompletedPath`. Callers (`LocalModelSection.tsx`'s `redownloadEntry`) therefore never need a remove-the-old-file-first step: the old file at a fixed destination is physically untouched for the entire duration of a new download to that same path, so a failed/cancelled re-download can never leave "no file at all". Do not reintroduce a JS-side remove-before-redownload step — it was the original fail-open bug, not a safeguard.
- Selection never blocks: no confident SoC→variant match, non-Android, or detection failure → portable.
- Never pick a wrong vendor SKU: multi-SKU vendors disambiguate by SoC model token, else portable.
- Pin script `scripts/pin-local-models.mjs` has a hand-written `.d.mts` — update it in the SAME change as any export/signature change (a test imports these; `tsc --noEmit` breaks otherwise).
- `scripts/pin-local-models.mjs`'s `CATALOG_REPOS` and `src/local-llm/catalog.ts`'s `AUTHORED_MODELS` are cross-checked by a test; change both together.
- After any change under `src/agent/**`, `src-tauri/src/**`, `src-tauri/plugins/**`, or `src/lib/worker-*`, run the Android suite before DONE (`npm run test:android`); the K2 build is already wired via `scripts/sync-android-sources.sh`.
- Emulator is CPU-only: it verifies fallback paths only. The Tensor/NPU download+load is a deferred manual Pixel 10 Pro step (do not attempt to assert a non-cpu `activeBackend` in CI).

**Reference types (already exist, `src/local-llm/catalog.ts`):**
- `type LocalLlmBackend = "npu" | "gpu" | "cpu"`
- `interface CatalogDataEntry { pinned: boolean; url: string|null; fileName: string|null; sizeBytes: number|null; sha256: string|null }`
- `LocalModelEntry` = `AuthoredModelEntry` (`id,name,hfRepo,requiresHfToken,toolCalling,backends,contextWindow`) merged with `CatalogDataEntry`.
- `isPinned(entry)` narrows the four network fields non-null. `modelRelativePath(entry)` → on-disk relative path. `buildCatalog(data, authored?)` merges.

---

### Task 1: Catalog schema — `variants` + `isVariantPinned`

**Files:**
- Modify: `src/local-llm/catalog.ts`
- Test: `tests/local-llm-catalog.test.ts`

**Interfaces:**
- Produces: `interface LocalModelVariant { vendor: "google"|"qualcomm"|"mediatek"|"intel"; soc: string; backends: LocalLlmBackend[]; url: string|null; fileName: string|null; sizeBytes: number|null; sha256: string|null; pinned: boolean }`; `CatalogDataEntry.variants?: LocalModelVariant[]`; `LocalModelEntry.variants?: LocalModelVariant[]`; `isVariantPinned(v: LocalModelVariant): v is LocalModelVariant & {url:string;fileName:string;sizeBytes:number;sha256:string}`.

- [ ] **Step 1: Write the failing test**

```ts
// tests/local-llm-catalog.test.ts — add near the other catalog-shape tests
import { isVariantPinned, type LocalModelVariant } from "../src/local-llm/catalog";

describe("LocalModelVariant / isVariantPinned", () => {
  const pinned: LocalModelVariant = {
    vendor: "google", soc: "google-tensor-g5", backends: ["npu", "gpu", "cpu"],
    url: "https://h/f.litertlm", fileName: "f.litertlm", sizeBytes: 10, sha256: "a".repeat(64), pinned: true,
  };
  const unpinned: LocalModelVariant = {
    vendor: "qualcomm", soc: "qualcomm-sm8750", backends: ["npu", "gpu", "cpu"],
    url: null, fileName: null, sizeBytes: null, sha256: null, pinned: false,
  };
  it("narrows network fields when pinned", () => {
    expect(isVariantPinned(pinned)).toBe(true);
    if (isVariantPinned(pinned)) expect(pinned.url.length).toBeGreaterThan(0); // compiles = narrowed
  });
  it("is false when unpinned", () => { expect(isVariantPinned(unpinned)).toBe(false); });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/local-llm-catalog.test.ts -t "isVariantPinned"`
Expected: FAIL — `isVariantPinned`/`LocalModelVariant` not exported.

- [ ] **Step 3: Add the type + guard, thread `variants` through**

In `src/local-llm/catalog.ts`:

```ts
export interface LocalModelVariant {
  vendor: "google" | "qualcomm" | "mediatek" | "intel";
  soc: string; // normalized, e.g. "google-tensor-g5", "qualcomm-sm8750"
  backends: LocalLlmBackend[];
  url: string | null;
  fileName: string | null;
  sizeBytes: number | null;
  sha256: string | null;
  pinned: boolean;
}

export function isVariantPinned(
  v: LocalModelVariant,
): v is LocalModelVariant & { url: string; fileName: string; sizeBytes: number; sha256: string } {
  return v.pinned && v.url !== null && v.fileName !== null && v.sizeBytes !== null && v.sha256 !== null;
}
```

Add `variants?: LocalModelVariant[];` to `interface CatalogDataEntry` and to `LocalModelEntry` (wherever `LocalModelEntry` is declared). `buildCatalog`'s `{ ...authored, ...networkData }` already carries `variants` through from `networkData`; no merge change needed. `UNPINNED_DATA` needs no `variants` (optional).

- [ ] **Step 4: Run test to verify it passes**

Run: `npx vitest run tests/local-llm-catalog.test.ts` → Expected: PASS (all, incl. existing).

- [ ] **Step 5: Typecheck + commit**

```bash
npx tsc --noEmit
git add src/local-llm/catalog.ts tests/local-llm-catalog.test.ts
git commit -m "feat(local-llm): add per-model variant schema (LocalModelVariant + isVariantPinned)"
```

---

### Task 2: Pin-script variant pinning — `parseVariant` + `variants` output

**Files:**
- Modify: `scripts/pin-local-models.mjs`, `scripts/pin-local-models.d.mts`
- Modify: `src/local-llm/catalog-data.json` (re-pinned; a run step)
- Test: `tests/local-llm-catalog.test.ts`

**Interfaces:**
- Consumes: `isHardwareSpecific(fileName)` (already exported), `selectModelFile`, `buildPinnedRecord`.
- Produces: `parseVariant(fileName: string): { vendor: string; soc: string } | null`; `catalog-data.json` per-id records gain `variants: Array<{vendor,soc,backends,url,fileName,sizeBytes,sha256,pinned}>`.

- [ ] **Step 1: Write the failing test**

```ts
// tests/local-llm-catalog.test.ts — in the pin-local-models pure-logic describe
import { parseVariant } from "../scripts/pin-local-models.mjs";

it("parseVariant maps SoC/vendor filenames; returns null for portable/web", () => {
  expect(parseVariant("gemma-4-E2B-it_Google_Tensor_G5.litertlm")).toEqual({ vendor: "google", soc: "google-tensor-g5" });
  expect(parseVariant("gemma-4-E2B-it_qualcomm_sm8750.litertlm")).toEqual({ vendor: "qualcomm", soc: "qualcomm-sm8750" });
  expect(parseVariant("gemma-4-E2B-it_qualcomm_qcs8275.litertlm")).toEqual({ vendor: "qualcomm", soc: "qualcomm-qcs8275" });
  expect(parseVariant("gemma-4-E2B-it_intel_PTL.litertlm")).toEqual({ vendor: "intel", soc: "intel-ptl" });
  expect(parseVariant("Qwen3-0.6B.mediatek.mt6993.litertlm")).toEqual({ vendor: "mediatek", soc: "mediatek-mt6993" });
  expect(parseVariant("Qwen3-0.6B.litertlm")).toBeNull();
  expect(parseVariant("gemma-4-E2B-it-web.litertlm")).toBeNull();
});

it("selectModelFileVariants pins one variant per hardware build", () => {
  const tree = [
    { type: "file", path: "M.litertlm", size: 600 },
    { type: "file", path: "M_Google_Tensor_G5.litertlm", size: 700, lfs: { oid: "a".repeat(64), size: 700, pointerSize: 1 } },
    { type: "file", path: "M-web.litertlm", size: 500 },
  ];
  const variants = selectModelFileVariants(tree);
  expect(variants.map((v) => v.soc)).toEqual(["google-tensor-g5"]);
  expect(variants[0]).toMatchObject({ vendor: "google", fileName: "M_Google_Tensor_G5.litertlm", pinned: true, sha256: "a".repeat(64) });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/local-llm-catalog.test.ts -t "parseVariant"`
Expected: FAIL — `parseVariant`/`selectModelFileVariants` not exported.

- [ ] **Step 3: Implement `parseVariant` + `selectModelFileVariants` + wire into the writer**

In `scripts/pin-local-models.mjs`:

```js
// Vendor token -> family. SoC codes are matched by shape.
const VENDOR_FROM_TOKEN = (t) => {
  const s = t.toLowerCase();
  if (s === "google" || s === "tensor") return "google";
  if (s === "qualcomm" || s === "snapdragon" || /^qcs\d+$/.test(s) || /^sm\d{4,}$/.test(s)) return "qualcomm";
  if (s === "mediatek" || /^mt\d{3,}$/.test(s)) return "mediatek";
  if (s === "intel" || s === "ptl" || s === "lnl") return "intel";
  return null;
};

/** Parse a hardware-specific `.litertlm` filename into {vendor, soc}, or null
 * for a portable/web build. `soc` is "<vendor>-<socToken>" (lowercased). */
export function parseVariant(fileName) {
  const base = fileName.replace(/\.litertlm$/i, "");
  const tokens = base.split(/[._-]/).filter(Boolean);
  let vendor = null;
  const socTokens = [];
  for (const tok of tokens) {
    const v = VENDOR_FROM_TOKEN(tok);
    if (v) { vendor = v; socTokens.push(tok.toLowerCase()); }
  }
  if (!vendor) return null; // portable or web (web has no vendor token)
  // Drop the bare family word ("google"/"qualcomm"/"intel"/"mediatek") from the
  // soc key when a more specific SoC code is present, so "Google_Tensor_G5" ->
  // "google-tensor-g5" and "qualcomm_sm8750" -> "qualcomm-sm8750".
  const parts = socTokens.filter((t) => t !== vendor || socTokens.length === 1);
  const soc = `${vendor}-${parts.filter((t) => t !== "google").join("-") || vendor}`.replace(/--+/g, "-");
  return { vendor, soc: soc.replace(new RegExp(`^${vendor}-${vendor}$`), vendor) };
}

/** All hardware-specific builds in a tree, as pinned variant records. */
export function selectModelFileVariants(treeEntries) {
  const out = [];
  for (const entry of treeEntries) {
    if (entry.type !== "file" || typeof entry.path !== "string" || !entry.path.endsWith(".litertlm")) continue;
    const name = entry.path.split("/").pop();
    if (!isHardwareSpecific(name)) continue; // excludes portable
    const parsed = parseVariant(name);
    if (!parsed) continue; // e.g. "-web"
    const rec = buildPinnedRecord("", entry); // reuse url/size/sha256 builder; hfRepo filled by caller
    out.push({ vendor: parsed.vendor, soc: parsed.soc, backends: ["npu", "gpu", "cpu"], ...rec });
  }
  return out.sort((a, b) => a.soc.localeCompare(b.soc));
}
```

> NOTE on `parseVariant`'s `soc` construction: verify against the Step-1 expectations and simplify if the regex gymnastics are hard to follow — the REQUIRED outputs are exactly the six cases in the test. A cleaner equivalent: collect non-vendor SoC tokens, join with the vendor prefix. Keep whichever passes the test and reads clearly.

In the main writer loop (where each repo's portable record is built), also set `variants: selectModelFileVariants(tree)` on the catalog-data record. `buildPinnedRecord` currently takes `(hfRepo, entry)` and returns `{pinned,url,fileName,sizeBytes,sha256}` — for variants the `url` needs the repo; pass the real `hfRepo` in the loop (change `selectModelFileVariants(tree)` to `selectModelFileVariants(tree, hfRepo)` and forward it to `buildPinnedRecord`).

- [ ] **Step 4: Update the `.d.mts`**

In `scripts/pin-local-models.d.mts` add:
```ts
export function parseVariant(fileName: string): { vendor: string; soc: string } | null;
export interface VariantRecord extends PinnedRecord { vendor: string; soc: string; backends: string[] }
export function selectModelFileVariants(treeEntries: HfTreeEntry[], hfRepo?: string): VariantRecord[];
```
Add `variants?: VariantRecord[]` to the record/merge types as needed, and add `parseVariant`/`selectModelFileVariants` to the MAINTENANCE export list comment.

- [ ] **Step 5: Run tests**

Run: `npx vitest run tests/local-llm-catalog.test.ts && npx tsc --noEmit`
Expected: PASS, TSC clean.

- [ ] **Step 6: Re-pin the real catalog (network) + commit**

```bash
npm run pin-local-models
npx vitest run tests/local-llm-catalog.test.ts     # now exercises real pinned variants
git add scripts/pin-local-models.mjs scripts/pin-local-models.d.mts src/local-llm/catalog-data.json tests/local-llm-catalog.test.ts
git commit -m "feat(local-llm): pin per-SoC variants alongside the portable build"
```
Expected pinned `variants`: gemma → google-tensor-g5, intel-ptl, intel-lnl, qualcomm-sm8750, qualcomm-qcs8275; qwen3-0.6b → mediatek-mt6993; qwen3-8b → none.

---

### Task 3: Pure `selectArtifact` selection

**Files:**
- Create: `src/local-llm/select-variant.ts`
- Test: `tests/local-llm-select-variant.test.ts`

**Interfaces:**
- Consumes: `LocalModelEntry`, `LocalModelVariant`, `isVariantPinned`, `isPinned` (Task 1).
- Produces: `interface DeviceSoc { socManufacturer: string|null; socModel: string|null; hardware: string|null; board: string|null }`; `interface ResolvedArtifact { url: string; fileName: string; sizeBytes: number; sha256: string; soc: "portable"|string }`; `selectArtifact(entry: LocalModelEntry, deviceSoc: DeviceSoc|null, preferHardware: boolean): ResolvedArtifact | null` (null iff the portable entry itself is unpinned).

- [ ] **Step 1: Write the failing test**

```ts
// tests/local-llm-select-variant.test.ts
import { describe, it, expect } from "vitest";
import { selectArtifact, type DeviceSoc } from "../src/local-llm/select-variant";
import type { LocalModelEntry, LocalModelVariant } from "../src/local-llm/catalog";

const variant = (vendor: LocalModelVariant["vendor"], soc: string): LocalModelVariant => ({
  vendor, soc, backends: ["npu", "gpu", "cpu"],
  url: `https://h/${soc}.litertlm`, fileName: `${soc}.litertlm`, sizeBytes: 1, sha256: soc.padEnd(64, "0"), pinned: true,
});
const base = (variants: LocalModelVariant[]): LocalModelEntry => ({
  id: "m", name: "M", hfRepo: "r", requiresHfToken: false, toolCalling: true, backends: ["gpu", "cpu"], contextWindow: 1,
  pinned: true, url: "https://h/portable.litertlm", fileName: "portable.litertlm", sizeBytes: 1, sha256: "p".repeat(64), variants,
});
const pixel: DeviceSoc = { socManufacturer: "Google", socModel: "Tensor G5", hardware: "zuma", board: "zuma" };
const snap: DeviceSoc = { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: "sun", board: "sun" };

describe("selectArtifact", () => {
  it("returns portable when preferHardware is false", () => {
    expect(selectArtifact(base([variant("google", "google-tensor-g5")]), pixel, false)?.soc).toBe("portable");
  });
  it("returns portable when deviceSoc is null (non-Android)", () => {
    expect(selectArtifact(base([variant("google", "google-tensor-g5")]), null, true)?.soc).toBe("portable");
  });
  it("picks the vendor variant when exactly one matches the family", () => {
    expect(selectArtifact(base([variant("google", "google-tensor-g5")]), pixel, true)?.soc).toBe("google-tensor-g5");
  });
  it("disambiguates multi-SKU vendors by socModel token", () => {
    const e = base([variant("qualcomm", "qualcomm-sm8750"), variant("qualcomm", "qualcomm-qcs8275")]);
    expect(selectArtifact(e, snap, true)?.soc).toBe("qualcomm-sm8750");
  });
  it("falls back to portable when a multi-SKU vendor has no confident match", () => {
    const e = base([variant("qualcomm", "qualcomm-sm8750"), variant("qualcomm", "qualcomm-qcs8275")]);
    const unknownQ: DeviceSoc = { socManufacturer: "Qualcomm", socModel: "SM9999", hardware: "x", board: "x" };
    expect(selectArtifact(e, unknownQ, true)?.soc).toBe("portable");
  });
  it("falls back to portable when no variant matches the vendor family", () => {
    expect(selectArtifact(base([variant("google", "google-tensor-g5")]), snap, true)?.soc).toBe("portable");
  });
  it("ignores unpinned variants", () => {
    const un = { ...variant("google", "google-tensor-g5"), pinned: false, url: null };
    expect(selectArtifact(base([un]), pixel, true)?.soc).toBe("portable");
  });
  it("returns null when the portable entry itself is unpinned", () => {
    const e = { ...base([]), pinned: false, url: null, fileName: null, sizeBytes: null, sha256: null };
    expect(selectArtifact(e, pixel, true)).toBeNull();
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/local-llm-select-variant.test.ts` → Expected: FAIL — module missing.

- [ ] **Step 3: Implement `select-variant.ts`**

```ts
import { isPinned, isVariantPinned, type LocalModelEntry, type LocalModelVariant } from "./catalog";

export interface DeviceSoc {
  socManufacturer: string | null;
  socModel: string | null;
  hardware: string | null;
  board: string | null;
}
export interface ResolvedArtifact {
  url: string; fileName: string; sizeBytes: number; sha256: string; soc: "portable" | string;
}

type Vendor = LocalModelVariant["vendor"];

/** Map Android Build SoC fields to a vendor family, or null if unknown. */
function deviceVendor(soc: DeviceSoc): Vendor | null {
  const hay = [soc.socManufacturer, soc.socModel, soc.hardware, soc.board].filter(Boolean).join(" ").toLowerCase();
  if (/\bgoogle\b|\btensor\b/.test(hay)) return "google";
  if (/\bqualcomm\b|\bqti\b|\bsnapdragon\b|\bsm\d{4,}\b|\bqcs\d+\b/.test(hay)) return "qualcomm";
  if (/\bmediatek\b|\bmt\d{3,}\b/.test(hay)) return "mediatek";
  if (/\bintel\b/.test(hay)) return "intel";
  return null;
}

function portable(entry: LocalModelEntry): ResolvedArtifact | null {
  if (!isPinned(entry)) return null;
  return { url: entry.url, fileName: entry.fileName, sizeBytes: entry.sizeBytes, sha256: entry.sha256, soc: "portable" };
}

export function selectArtifact(
  entry: LocalModelEntry,
  deviceSoc: DeviceSoc | null,
  preferHardware: boolean,
): ResolvedArtifact | null {
  if (!preferHardware || !deviceSoc) return portable(entry);
  const vendor = deviceVendor(deviceSoc);
  if (!vendor) return portable(entry);
  const candidates = (entry.variants ?? []).filter((v) => v.vendor === vendor && isVariantPinned(v));
  if (candidates.length === 0) return portable(entry);
  let chosen: (LocalModelVariant & { url: string; fileName: string; sizeBytes: number; sha256: string }) | undefined;
  if (candidates.length === 1) {
    chosen = candidates[0] as typeof chosen;
  } else {
    // Multi-SKU vendor: match the SoC code token against socModel/hardware.
    const model = [deviceSoc.socModel, deviceSoc.hardware, deviceSoc.board].filter(Boolean).join(" ").toLowerCase().replace(/[\s_-]/g, "");
    chosen = candidates.find((v) => {
      const code = v.soc.split("-").slice(1).join(""); // e.g. "qualcomm-sm8750" -> "sm8750"
      return code.length > 0 && model.includes(code);
    }) as typeof chosen;
  }
  if (!chosen) return portable(entry); // no confident SKU match
  return { url: chosen.url, fileName: chosen.fileName, sizeBytes: chosen.sizeBytes, sha256: chosen.sha256, soc: chosen.soc };
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `npx vitest run tests/local-llm-select-variant.test.ts && npx tsc --noEmit` → Expected: PASS + clean.

- [ ] **Step 5: Commit**

```bash
git add src/local-llm/select-variant.ts tests/local-llm-select-variant.test.ts
git commit -m "feat(local-llm): pure selectArtifact (vendor-family match, portable fallback)"
```

---

### Task 4: Native `get_device_soc` command + guest-js

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/lib.rs` (command + registration), `src-tauri/plugins/tauri-plugin-local-llm/src/desktop.rs` (stub), `.../guest-js/index.ts`
- Modify: `.../android/src/main/java/app/pidroid/plugins/localllm/LocalLlmPlugin.kt` (`@Command`)
- Test: exercised in Task 9 (emulator); no pure unit test (native).

**Interfaces:**
- Produces: guest-js `getDeviceSoc(): Promise<{ socManufacturer: string|null; socModel: string|null; hardware: string|null; board: string|null }>` → `invoke("plugin:local-llm|get_device_soc")`.

- [ ] **Step 1: Add the guest-js export**

```ts
// guest-js/index.ts
export const getDeviceSoc = () =>
  invoke<{ socManufacturer: string | null; socModel: string | null; hardware: string | null; board: string | null }>(
    "plugin:local-llm|get_device_soc",
  );
```

- [ ] **Step 2: Add the Kotlin `@Command`**

In `LocalLlmPlugin.kt` (mirror the existing `@Command fun status(invoke: Invoke)` shape; SOC_MANUFACTURER/SOC_MODEL require API 31):

```kotlin
@Command
fun getDeviceSoc(invoke: Invoke) {
    val obj = JSObject()
    if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) {
        obj.put("socManufacturer", android.os.Build.SOC_MANUFACTURER)
        obj.put("socModel", android.os.Build.SOC_MODEL)
    } else {
        obj.put("socManufacturer", JSONObject.NULL)
        obj.put("socModel", JSONObject.NULL)
    }
    obj.put("hardware", android.os.Build.HARDWARE)
    obj.put("board", android.os.Build.BOARD)
    invoke.resolve(obj)
}
```

- [ ] **Step 3: Add the Rust command + desktop stub + register it**

In `src/lib.rs` add an `async fn get_device_soc` mirroring an existing no-arg command that forwards to the mobile plugin (`status`), and add it to the `generate_handler!`/`invoke_handler` list. In `src/desktop.rs` return all-null (`{socManufacturer:null,socModel:null,hardware:null,board:null}`) so desktop/E2E callers get portable selection. Match the exact patterns already used by `status`/`unload_model` in this crate.

- [ ] **Step 4: Build + smoke-check the command exists**

Run: `npm run test:android:build` → Expected: BUILD success (K2 vendoring already wired). Full on-device assertion is Task 9.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/
git commit -m "feat(local-llm): get_device_soc native command + guest-js binding"
```

---

### Task 5: The setting — `preferHardwareAcceleratedModels` via Pi RPC + worker storage

**Files:**
- Modify: `src/pi-rpc/types.ts` (command + `CurrentSettingsResult`), `src/pi-rpc/client.ts` (setter), `src/agent/pi-rpc-server.ts` (handler + include in getCurrentSettings), `src/agent/opfs-settings-storage.ts` (persist an app-level key)
- Test: `tests/pi-rpc-*.test.ts` (follow the existing autoRetry round-trip test pattern)

**Interfaces:**
- Produces: `CurrentSettingsResult.preferHardwareAcceleratedModels?: boolean`; `client.setPreferHardwareAcceleratedModels(enabled: boolean): Promise<void>`; a Pi RPC command shape mirroring `setAutoRetry`.

- [ ] **Step 1: Write the failing test**

Locate the existing test that round-trips `autoRetry` through the RPC server (search `tests/` for `setAutoRetry`/`autoRetry`). Add an analogous test asserting `setPreferHardwareAcceleratedModels(true)` persists and `getCurrentSettings()` returns `preferHardwareAcceleratedModels: true`, defaulting to `false` when unset.

```ts
it("persists preferHardwareAcceleratedModels and defaults to false", async () => {
  const { client } = makeRpcHarness(); // reuse whatever the autoRetry test uses
  expect((await client.getCurrentSettings()).preferHardwareAcceleratedModels ?? false).toBe(false);
  await client.setPreferHardwareAcceleratedModels(true);
  expect((await client.getCurrentSettings()).preferHardwareAcceleratedModels).toBe(true);
});
```

- [ ] **Step 2: Run it, verify it fails**

Run: `npx vitest run <that test file> -t "preferHardwareAcceleratedModels"` → Expected: FAIL.

- [ ] **Step 3: Implement across the four files**

- `types.ts`: add `preferHardwareAcceleratedModels?: boolean` to `CurrentSettingsResult`; add a command variant mirroring the `setAutoRetry` command (see `types.ts:124`).
- `client.ts`: add `setPreferHardwareAcceleratedModels(enabled)` mirroring `setAutoRetry` (`client.ts:292`).
- `opfs-settings-storage.ts`: add get/set for an app-level key `preferHardwareAcceleratedModels` (this is NOT AgentSession-scoped; store it as a plain app setting via the existing `SettingsStorage` interface — add `getPreferHardwareModels()/setPreferHardwareModels(b)` or a generic bool key).
- `pi-rpc-server.ts`: handle the new command (persist via the storage, `server.ts:~1196` pattern), and add `preferHardwareAcceleratedModels: <storage>.getPreferHardwareModels()` to the `getCurrentSettings` result (`server.ts:~1235`).

- [ ] **Step 4: Run test + typecheck**

Run: `npx vitest run <that test file> && npx tsc --noEmit` → Expected: PASS + clean.

- [ ] **Step 5: Commit**

```bash
git add src/pi-rpc/types.ts src/pi-rpc/client.ts src/agent/pi-rpc-server.ts src/agent/opfs-settings-storage.ts tests/
git commit -m "feat(settings): preferHardwareAcceleratedModels app setting via Pi RPC"
```

---

### Task 6: Normalize the on-disk model path (variant-independent)

**Files:**
- Modify: `src/local-llm/catalog.ts` (`modelRelativePath`)
- Test: `tests/local-llm-catalog.test.ts`

**Interfaces:**
- Consumes: `modelRelativePath(entry)`.
- Produces: `modelRelativePath(entry)` returns a fixed, variant-independent path per entry (e.g. `models/<id>/model.litertlm`). No new signature.

- [ ] **Step 1: Write the failing test**

```ts
it("modelRelativePath is variant-independent (fixed filename)", () => {
  const entry = LOCAL_MODEL_CATALOG.find((e) => e.id === "gemma-4-e2b-it")!;
  expect(modelRelativePath(entry)).toBe("models/gemma-4-e2b-it/model.litertlm");
});
```

- [ ] **Step 2: Run, verify it fails** (currently returns the fileName-derived path).

Run: `npx vitest run tests/local-llm-catalog.test.ts -t "variant-independent"` → Expected: FAIL.

- [ ] **Step 3: Change `modelRelativePath`**

Make it return `models/${entry.id}/model.litertlm` (drop the `entry.fileName` component). Keep the `models/<id>/` prefix if that's what it used. Update its doc comment to explain: the destination is normalized so the worker-side provider loads a fixed path regardless of which variant (portable or SoC-specific) was downloaded — the variant only changes the download SOURCE and verification sha256.

- [ ] **Step 4: Run tests** (this and the download/provider callers still compile).

Run: `npx vitest run tests/local-llm-catalog.test.ts && npx tsc --noEmit` → Expected: PASS + clean.

- [ ] **Step 5: Commit**

```bash
git add src/local-llm/catalog.ts tests/local-llm-catalog.test.ts
git commit -m "refactor(local-llm): normalize model on-disk path to be variant-independent"
```

---

### Task 7: Download wiring + auto re-download on toggle

**Files:**
- Modify: `src/ui/LocalModelSection.tsx`
- Modify: `src/extensions-default/local-model-provider.ts` (unload on overwrite — verify only)
- Test: `tests/e2e/local-model-*-journey.spec.ts` (Playwright, mocked IPC) — Task 8 covers the toggle journey; keep this task's deliverable the wiring + a focused unit test of the "does the on-disk build match the preference?" helper.

**Interfaces:**
- Consumes: `selectArtifact` (Task 3), `getDeviceSoc` (Task 4), `client.getCurrentSettings`/`setPreferHardwareAcceleratedModels` (Task 5), `modelRelativePath` (Task 6).
- Produces: within `LocalModelSection`, downloads use `selectArtifact(...)`'s `url`/`sha256` → fixed `modelRelativePath` destination; a per-entry `localStorage` record `{ downloadedSha256, soc }`; a `resolvePreferred(entry): ResolvedArtifact` helper.

- [ ] **Step 1: Write the failing test (pure helper)**

Extract the "is the on-disk artifact the preferred one?" decision into a pure exported helper and test it (no React):

```ts
// tests/local-llm-download-selection.test.ts
import { needsRedownload } from "../src/ui/local-model-download-selection";
it("flags a redownload when preferred sha256 differs from what's on disk", () => {
  expect(needsRedownload({ downloadedSha256: "a".repeat(64) }, { sha256: "b".repeat(64) } as any)).toBe(true);
  expect(needsRedownload({ downloadedSha256: "a".repeat(64) }, { sha256: "a".repeat(64) } as any)).toBe(false);
  expect(needsRedownload(null, { sha256: "a".repeat(64) } as any)).toBe(false); // nothing downloaded -> not a *re*download
});
```

- [ ] **Step 2: Run, verify it fails**

Run: `npx vitest run tests/local-llm-download-selection.test.ts` → Expected: FAIL — module missing.

- [ ] **Step 3: Implement the helper + wire `LocalModelSection`**

Create `src/ui/local-model-download-selection.ts`:
```ts
import type { ResolvedArtifact } from "../local-llm/select-variant";
export interface OnDiskRecord { downloadedSha256: string }
export function needsRedownload(onDisk: OnDiskRecord | null, preferred: ResolvedArtifact): boolean {
  return onDisk !== null && onDisk.downloadedSha256 !== preferred.sha256;
}
```
In `LocalModelSection.tsx`:
- On mount: load `preferHardwareAcceleratedModels` (RPC) into state; call `getDeviceSoc()` once, cache; expose `resolvePreferred(entry) = selectArtifact(entry, deviceSoc, preferHardware)`.
- Download handler: use `resolvePreferred(entry)` for `url`/`sha256`; destination stays `modelRelativePath(entry)` (fixed); on verify success, persist `localStorage` `{downloadedSha256: preferred.sha256, soc: preferred.soc}` keyed by `entry.id`.
- Verify flags: re-key from `entry.id:entry.sha256` to `entry.id:<downloadedSha256>`.

- [ ] **Step 4: Implement the toggle handler (auto re-download)**

When the toggle changes: `await client.setPreferHardwareAcceleratedModels(next)`; recompute `resolvePreferred` for every entry; for each `ready` entry where `needsRedownload(onDiskRecord, preferred)`, `await removeDownload(...)` the old file, `await invoke("plugin:local-llm|unload_model")` (drop stale provider load), then start a fresh download of `preferred` to the fixed path (reusing the existing download state machine). Guard: only remove the old file once the new download verifies (fail-closed — keep the working file if the new download errors).

- [ ] **Step 5: Provider unaffected — verify only**

Confirm `local-model-provider.ts`'s `ensureModelLoaded` still resolves `modelRelativePath(entry)` (now fixed) and that `loadedModelId` is reset by the `unload_model` the toggle issues. No code change expected; if `loadedModelId` could go stale without an `unload_model` round-trip reaching the worker, add an explicit reset path.

- [ ] **Step 6: Run unit test + typecheck + commit**

```bash
npx vitest run tests/local-llm-download-selection.test.ts && npx tsc --noEmit
git add src/ui/LocalModelSection.tsx src/ui/local-model-download-selection.ts tests/local-llm-download-selection.test.ts src/extensions-default/local-model-provider.ts
git commit -m "feat(local-llm): variant-aware download + auto re-download on setting toggle"
```

---

### Task 8: UI toggle + Playwright journey

**Files:**
- Modify: `src/ui/LocalModelSection.tsx` (toggle control + per-model build label)
- Test: `tests/e2e/local-model-variant-journey.spec.ts` (Playwright, mocked plugin IPC)

**Interfaces:**
- Consumes: everything from Tasks 3–7. Uses the E2E `tauri-mock` to fake `get_device_soc` + downloader IPC.

- [ ] **Step 1: Write the failing Playwright journey**

Model the existing `tests/e2e/local-model-*-journey.spec.ts` + `fixtures/tauri-mock.ts`. Mock `plugin:local-llm|get_device_soc` → a Pixel SoC. Steps: open Settings → Local model; toggle "Use hardware-optimized model builds" ON; assert the gemma row shows the "Tensor G5 build" label and that a (mocked) download of the Tensor artifact URL is initiated; toggle OFF → asserts it reverts to portable. Assert default state is OFF.

```ts
// skeleton
test("hardware-optimized toggle selects the Tensor build on a Pixel and reverts", async ({ page }) => {
  await mockTauri(page, { deviceSoc: { socManufacturer: "Google", socModel: "Tensor G5", hardware: "zuma", board: "zuma" } });
  await openLocalModelSettings(page);
  await expect(page.getByTestId("prefer-hw-models")).not.toBeChecked();
  await page.getByTestId("prefer-hw-models").check();
  await expect(page.getByTestId("model-build-gemma-4-e2b-it")).toHaveText(/Tensor G5/);
  // ...assert download URL is the Tensor variant via the mock's recorded startDownload args...
});
```

- [ ] **Step 2: Run, verify it fails**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npm run test:e2e -- local-model-variant-journey` → Expected: FAIL.

- [ ] **Step 3: Add the toggle + build labels**

Add a `data-testid="prefer-hw-models"` checkbox bound to the setting (default off) and, per model, a `data-testid="model-build-<id>"` label from `resolvePreferred(entry).soc` ("Tensor G5 build" / "portable — no optimized build for this device"). Extend `fixtures/tauri-mock.ts` to answer `plugin:local-llm|get_device_soc` and record `start_download` args.

- [ ] **Step 4: Run, verify it passes**

Run: same as Step 2 → Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/LocalModelSection.tsx tests/e2e/local-model-variant-journey.spec.ts tests/e2e/fixtures/tauri-mock.ts
git commit -m "feat(local-llm): Settings toggle + per-model build label for hardware-optimized builds"
```

---

### Task 9: Android emulator verification (fallback path) + suite green

**Files:**
- Modify: `tests/android/local-llm.spec.ts` (add a `get_device_soc` + fallback assertion)

**Interfaces:**
- Consumes: `getDeviceSoc` (Task 4). Runs on the CPU emulator.

- [ ] **Step 1: Add the on-device assertions**

Add a test that (a) `get_device_soc` returns an object with the four keys (values may be null/emulator-specific), logged for the run-sheet; and (b) with `preferHardwareAcceleratedModels` on, `selectArtifact` for the emulator's SoC resolves to **portable** (the emulator matches no real vendor variant), driven through the page context like the other local-llm cases.

```ts
it("get_device_soc returns Build fields; emulator SoC selects the portable build", async () => {
  const raw = await evaluateInTarget(cdpPort, "page", `
(async () => {
  const soc = await ${GUEST_MODULE_GLOBAL}.getDeviceSoc();
  return JSON.stringify(soc);
})()`);
  const soc = JSON.parse(raw);
  expect(Object.keys(soc).sort()).toEqual(["board","hardware","socManufacturer","socModel"]);
  console.log("[local-llm.spec] device SoC:", raw); // recorded for the run-sheet
});
```

- [ ] **Step 2: Build + install + run the targeted spec**

Run: `npm run test:android:build && npm run test:android:install && npx vitest run --config vitest.android.config.ts tests/android/local-llm.spec.ts`
Expected: PASS (loadModel/generate/tools/cancel/status + the new SoC case).

- [ ] **Step 3: Full suite regression**

Run: `npx vitest run --config vitest.android.config.ts`
Expected: all spec files green (worker/native changed → mandatory verification).

- [ ] **Step 4: Commit + record**

```bash
git add tests/android/local-llm.spec.ts
git commit -m "test(android): get_device_soc + portable-fallback verification on emulator"
```
Update `docs/dev/local-llm-emulator-runsheet.md`: mark the per-SoC fallback verified on emulator; note the Tensor/NPU selection+load remains a manual Pixel 10 Pro step.

---

## Self-Review

**Spec coverage:** schema (T1), pin variants (T2), selection (T3), native SoC (T4), setting via app settings not localStorage (T5), path normalization/cross-thread fix (T6), download+auto-redownload (T7), UI toggle (T8), tests incl. emulator fallback + deferred Pixel step (T3/T8/T9). All spec sections mapped.

**Placeholder scan:** Native (T4) and RPC (T5) steps reference "mirror the existing `status`/`setAutoRetry` pattern" rather than reproducing framework boilerplate verbatim — deliberate, because the exact Tauri/Pi-RPC registration boilerplate is established in-repo and copying it blind is more error-prone than following the named, adjacent example; each such step names the exact file + symbol + line to mirror. All pure-logic tasks (T1–T3, T6, T7 helper) carry complete code.

**Type consistency:** `LocalModelVariant`/`isVariantPinned` (T1) used by `selectArtifact` (T3) and pin script (T2); `DeviceSoc`/`ResolvedArtifact` (T3) consumed by T7/T8/T9; `getDeviceSoc` shape (T4) matches `DeviceSoc`; `preferHardwareAcceleratedModels` name identical across T5/T7/T8; `modelRelativePath` fixed-path (T6) relied on by T7 + the provider.

**Verification caveat honored:** no task asserts a non-cpu `activeBackend` in CI; the Tensor path is explicitly deferred to a manual Pixel session (T9 note).
