# Per-SoC local-model variant selection

**Status:** design (approved 2026-07-25), pending implementation plan.
**Branch:** `claude/per-soc-model-selection` (off `claude/pidroid-local-model-integration-11sm03`).

## Goal

Let a device download and run a **SoC-optimized** LiteRT-LM model build (e.g.
`gemma-4-E2B-it_Google_Tensor_G5.litertlm` on a Pixel 10 Pro, which can use the Tensor TPU)
instead of the portable build — behind a setting that **defaults OFF** (portable). The portable
build already runs everywhere via GPU/CPU; the optimized build is a performance opt-in.

Decisions taken (2026-07-25):

- **All vendor families** (Google Tensor, Qualcomm, MediaTek, Intel), not Tensor-only.
- **Auto re-download on toggle** — flipping the setting re-fetches the now-preferred artifact for
  any already-downloaded model.
- **Vendor-family matching** — match the device's SoC vendor, disambiguating multi-SKU vendors by
  SoC model, and fall back to portable when there is no confident match.
- **Setting lives in the app settings system** (worker `SettingsManager`/`OPFSSettingsStorage` via
  Pi RPC), NOT `localStorage` — consistent with `autoCompaction`/`autoRetry`.

## Non-goals / verification caveat

The x86_64 CPU emulator has no NPU/GPU/TPU, so it can only verify the **fallback** paths (setting
off → portable; setting on but no matching variant, or non-Android → portable) and the pure
selection logic. The actual SoC-variant download + accelerator load is a **manual Pixel 10 Pro
step** (spec §Validation of the parent design; recorded, not CI-gated). Multimodal/vision backends
are out of scope (v1 models are text-only).

## Current state (what exists today)

- `src/local-llm/catalog.ts`: `LocalModelEntry` = `{ id, hfRepo, url, fileName, sizeBytes, sha256,
  pinned, backends }` — ONE artifact per model. `catalog-data.json` holds the network-derived
  fields, filled by `npm run pin-local-models`. `modelRelativePath(entry)` → the on-disk relative
  path (derived from `entry.fileName`). `isPinned` narrows the four network fields together.
- `scripts/pin-local-models.mjs`: `selectModelFile` picks the largest **portable** `.litertlm`
  (`isHardwareSpecific` excludes SoC/NPU/web builds). `.d.mts` declares its exports for the test.
- `src/ui/LocalModelSection.tsx`: download/verify/delete UI, using `@pidroid/plugin-file-downloader`
  (`startDownload`/`sha256`/`getDownloadsRoot`/...) + the catalog. Persists verify flags in
  `localStorage` keyed by `entry.id:entry.sha256`.
- `src/extensions-default/local-model-provider.ts` (worker): registers the `pidroid-local` provider;
  `ensureModelLoaded` resolves `joinDownloadsPath(getDownloadsRoot(), modelRelativePath(entry))` and
  calls `plugin:local-llm|load_model`. **The worker has no `localStorage`.**
- Settings: `autoCompaction`/`autoRetry` persist via the worker `SettingsManager` and are read via
  Pi RPC `getCurrentSettings()` → `CurrentSettingsResult`; set via `client.setAutoCompaction`/etc.
  (`src/pi-rpc/{types,client}.ts`, `src/agent/pi-rpc-server.ts`, `src/agent/opfs-settings-storage.ts`).
- The `litert-community/*` repos publish, per model, a portable build plus SoC/vendor variants and a
  `-web` build. Coverage is **uneven**: `gemma-4-E2B-it` has google-tensor (`_Google_Tensor_G5`) + 2
  qualcomm (`_qualcomm_sm8750`, `_qualcomm_qcs8275`) + 2 intel (`_intel_PTL`, `_intel_LNL`);
  `Qwen3-0.6B` has only mediatek (`.mediatek.mt6993`); `Qwen3-8B` has none. Models with no matching
  variant simply use portable.

## Architecture

Six focused units, each independently testable:

### 1. Catalog schema (`src/local-llm/catalog.ts`, `catalog-data.json`)

Add an optional `variants` array to `LocalModelEntry`. Top-level fields remain the **portable
default** (unchanged). Each variant:

```ts
interface LocalModelVariant {
  vendor: "google" | "qualcomm" | "mediatek" | "intel"; // SoC vendor family
  soc: string;            // normalized SoC key, e.g. "google-tensor-g5", "qualcomm-sm8750"
  backends: LocalLlmBackend[];
  // network-derived, null until pinned — same gating as the top-level entry:
  url: string | null;
  fileName: string | null;
  sizeBytes: number | null;
  sha256: string | null;
  pinned: boolean;
}
```

`variants` is optional/absent-friendly (backward-compatible; existing entries need no `variants`).
Add an `isVariantPinned(v)` guard mirroring `isPinned`. `catalog-data.json` gains a `variants` array
per entry; the `CatalogDataEntry` type + `mergeCatalogData` extend to carry it.

### 2. Pin script (`scripts/pin-local-models.mjs`, `.d.mts`)

Keep the portable pick. Additionally: from the HF tree, take the builds `isHardwareSpecific` flags
(EXCLUDING `-web`), parse each filename into `{ vendor, soc }`, and pin each into `variants` (url /
fileName / sizeBytes / sha256, `pinned: true`). Export `parseVariant(fileName) -> {vendor, soc} |
null` and unit-test it. Update `.d.mts` (new export + `variants` on the record types) and the
`CATALOG_REPOS`-in-sync test. Filename → `{vendor, soc}`:

- `_Google_Tensor_G5` → `{ google, "google-tensor-g5" }`
- `_qualcomm_sm8750` / `_qualcomm_qcs8275` → `{ qualcomm, "qualcomm-sm8750" | "qualcomm-qcs8275" }`
- `_intel_PTL` / `_intel_LNL` → `{ intel, "intel-ptl" | "intel-lnl" }`
- `.mediatek.mt6993` → `{ mediatek, "mediatek-mt6993" }`

### 3. Native SoC detection (`tauri-plugin-local-llm`)

New **thin** command `plugin:local-llm|get_device_soc` → `{ socManufacturer, socModel, hardware,
board }` from Android `Build` (`SOC_MANUFACTURER`/`SOC_MODEL` on API ≥ 31; `HARDWARE`/`BOARD`
always). Add the Rust command (+ desktop stub returning nulls) and a guest-js `getDeviceSoc()`
export. Native does **no matching** — it only reports raw Build fields; all mapping is TS (testable).

### 4. Variant selection (pure TS — new `src/local-llm/select-variant.ts`)

`selectArtifact(entry, deviceSoc, preferHardware)` returns the portable fields or a variant's
`{ url, fileName, sha256, sizeBytes, soc }`:

1. `!preferHardware` or no `deviceSoc` → **portable**.
2. Map `deviceSoc.socManufacturer` → vendor family (`Google`→google, `Qualcomm`/`QTI`→qualcomm,
   `MediaTek`→mediatek, `Intel`→intel); fall back to parsing `hardware`/`board`. No family →
   portable.
3. Among that vendor's **pinned** variants: exactly one → use it; several → the one whose `soc`
   token appears (normalized) in `socModel`, else **portable** (never guess a wrong SKU).

Pure, dependency-free, fully unit-tested. Selection is authoritative on the main thread only (see §6).

### 5. The setting (app settings system)

Global boolean `preferHardwareAcceleratedModels`, **default false**. Persisted via the worker
`SettingsManager`/`OPFSSettingsStorage` as an app-level key (not AgentSession-scoped, unlike
`autoCompaction`/`autoRetry`, but through the same storage + Pi RPC plumbing). Surface it:

- `CurrentSettingsResult` (`src/pi-rpc/types.ts`) gains `preferHardwareAcceleratedModels?: boolean`.
- A Pi RPC setter command + `client.setPreferHardwareAcceleratedModels(enabled)`
  (`types.ts`/`client.ts`), handled in `pi-rpc-server.ts` (persist via the settings storage).
- Read in `getCurrentSettings()`.

### 6. Download wiring, on-disk path normalization, auto re-download (`LocalModelSection.tsx`,
`local-model-provider.ts`, `catalog.ts`)

**The cross-thread problem and its fix.** The provider (worker, no `localStorage`) currently loads
`modelRelativePath(entry)`, derived from the portable `fileName`. If the on-disk filename varied by
variant, the worker couldn't know which. **Fix: normalize the on-disk destination to a
variant-independent per-entry path** — `modelRelativePath(entry)` returns a fixed name (e.g.
`models/<id>/model.litertlm`) regardless of which artifact was fetched. The variant only changes the
**download source URL + verification sha256**; the provider keeps loading the fixed path, unchanged,
with **zero cross-thread variant state**.

Consequences:

- **Download** (`LocalModelSection`): read `preferHardwareAcceleratedModels` (RPC) + `getDeviceSoc()`
  (once, cached) → `selectArtifact(...)` → download that URL to the fixed path, verify against that
  artifact's sha256. Record the downloaded artifact's `sha256`+`soc` **in `localStorage`, alongside
  the existing verify flags** — this is UI-side implementation bookkeeping (only the main thread
  needs it, since the fixed path means the worker doesn't), NOT the user setting. The user
  *setting* alone lives in the app settings system (§5); this per-entry "what's on disk" record
  stays local to `LocalModelSection`, matching how verify flags already work.
- **Auto re-download on toggle**: when the setting flips, for each `ready` entry whose on-disk
  artifact ≠ the newly-preferred one, re-download the preferred artifact directly to the same fixed
  path (no remove-first step — see "fail-closed by construction" below), then
  `plugin:local-llm|unload_model` once the new download verifies, to drop any stale provider load.
  Reuses the existing download-progress UI.
- **Fail-closed by construction (fix round 1, Task 7 review):** `tauri-plugin-file-downloader`
  itself guarantees the swap is atomic, for EVERY download, not just model re-downloads. Every
  `start_download` targets an internal temp destination (`<finalPath>.pidroid-download-tmp`); only
  once `DownloadManager` reports the transfer complete does the plugin atomically rename the temp
  file onto the caller's requested final path (`File.renameTo`, a same-filesystem POSIX `rename(2)`,
  which atomically replaces an existing destination). The `onEvent` "complete" message and every
  `listDownloads()` row report the FINAL path, never the temp one. Net effect: the OLD file at a
  fixed destination is untouched for the entire duration of a new download to that same path — a
  failed/cancelled re-download leaves the old file exactly as it was, with no remove-first step
  needed at all. `LocalModelSection.tsx`'s `redownloadEntry` just starts the new download; on any
  failure before the swap (a synchronous start error, or `DownloadManager` reporting "failed") it
  reverts to the prior `ready` state instead of "idle", since the file genuinely never changed.
- **Provider** (`local-model-provider.ts`): unchanged load path; `loadedModelId` is invalidated via
  `unloadModel()` (native) once a re-download's sha256 verifies, and via the worker's
  `resetLoadedModel()` (wired through the existing `set_prefer_hardware_accelerated_models` Pi RPC
  handler, since that command already runs inside the worker) — the cross-realm `unload_model` call
  from the main-thread UI has no other way to invalidate the worker's own "already loaded" tracking.
- **Verify flags**: re-key from `entry.id:entry.sha256` to `entry.id:<downloaded-sha256>` so a
  variant swap invalidates the old flag.

### 7. UI (`LocalModelSection.tsx`)

A toggle: *"Use hardware-optimized model builds when available (larger downloads)"* (default off,
bound to the setting). When on, each model shows the applicable build ("Tensor G5 build",
"Qualcomm sm8750 build") or "portable — no optimized build for this device". Toggling triggers §6.

## Data flow (download, setting ON, Pixel)

```
Settings toggle ON ──RPC──> worker SettingsManager persists preferHardwareAcceleratedModels=true
LocalModelSection: getDeviceSoc() -> {socManufacturer:"Google", socModel:"Tensor G5", ...}
  selectArtifact(gemma, soc, true) -> variant {soc:"google-tensor-g5", url:..., sha256:...}
  startDownload(url -> fixed path models/gemma-4-e2b-it/model.litertlm); verify sha256
provider.ensureModelLoaded(gemma): load_model(models/gemma-4-e2b-it/model.litertlm, "auto")
  -> npu/gpu fallback -> activeBackend reflects the TPU/GPU on-device
```

## Error handling

- No matching variant / non-Android / detection fails → portable (never blocks).
- Unpinned variant (network fields null) → treated as absent → portable.
- Re-download failure on toggle → surfaced in the existing per-entry download error state, reverting
  to the prior `ready` state (old `downloadId`/`absolutePath`) rather than "idle". This is fail-closed
  BY CONSTRUCTION, not by an app-level remove-then-hope-it-works ordering: the file-downloader
  plugin never touches the fixed final destination until a new download has FULLY completed
  (temp-path-then-atomic-move — see §6), so an old, working file is physically incapable of being
  lost to a failed/cancelled/corrupt re-download attempt. The one residual gap: if `DownloadManager`
  itself reports the transfer complete (full byte count received) but the content is corrupt despite
  that (sha256 mismatch — e.g. a server serving wrong-but-complete bytes), the atomic move has
  already happened at the OS level by the time the app-level hash check catches it, so the entry
  correctly goes to "idle" (the corrupt file is deleted) rather than reverting to the old file. This
  is a narrower failure mode than a dropped/failed transfer (which `DownloadManager` itself would
  report as "failed", never reaching the move step at all) and was judged an acceptable trade-off
  rather than adding pre-move verification.

## Testing

- **Unit (vitest):** `selectArtifact` matrix (each vendor; multi-SKU disambiguation via socModel;
  no-confident-match → portable; setting off → portable; non-Android soc → portable);
  `parseVariant` filename cases; catalog schema/`isVariantPinned`; pin-script variant pinning;
  `CATALOG_REPOS` sync.
- **Android emulator:** `get_device_soc` returns the device's real Build fields; end-to-end fallback
  (emulator SoC → portable) with the setting on; existing local-llm/downloader suites stay green.
- **Playwright E2E:** Settings toggle → auto-re-download journey with mocked plugin IPC (portable →
  variant selection reflected in download state; toggle-off reverts).
- **Pixel 10 Pro (manual, deferred):** with the setting on, confirm the Tensor build is selected,
  downloaded, verified, and loads with a non-CPU `activeBackend`.

## Rollout

Ships behind the default-off setting, so no behavior change until a user opts in. Once a released
Tauri/plugins-workspace lands the `compilerOptions` migration, the K2 vendoring is independent of
this feature and unaffected.
