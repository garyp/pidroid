# Local-model variant coexistence (keep portable + optimized downloads side by side)

**Status:** design (approved 2026-07-31), pending implementation plan.
**Branch:** `claude/model-build-caching-xl9j6p`.
**Builds on:** [`2026-07-25-per-soc-model-selection-design.md`](2026-07-25-per-soc-model-selection-design.md) (the `preferHardwareAcceleratedModels` setting, `selectArtifact`, and the fixed-path normalization this spec changes).

## Goal

Toggling `preferHardwareAcceleratedModels` currently redownloads a model's entire `.litertlm` file
every time, because both variants (portable and the SoC-optimized build) share one fixed on-disk
path (`modelRelativePath(entry)` → `models/<id>/model.litertlm`). This makes A/B-testing the two
builds impractical — every toggle costs a multi-GB download.

Let a device keep **both** variants downloaded at once (per model): switching the setting becomes
instant when the target variant is already on disk, and only downloads when it truly isn't. Deletion
of a no-longer-wanted variant stays a manual, explicit user action — but downloads that no catalog
selection path can ever produce again (a model or variant removed from the catalog) get swept up
automatically so they don't linger as pure waste.

Decisions taken (2026-07-31):

- **No automatic TTL/LRU eviction of valid variants.** Both variants may sit on disk indefinitely;
  the user deletes explicitly, per variant, when they want the space back.
- **Automatic orphan cleanup only** for downloads nothing in the current catalog can select anymore:
  (a) a variant's on-disk slot gets superseded by a hash change — already covered by the existing
  atomic-rename-onto-a-fixed-path mechanism, not new work; (b) a model or a specific hardware variant
  is removed from the catalog entirely — swept on next app/model-list load.
- **Per-variant delete controls** in the UI, not one delete-both button — the whole point is being
  able to keep one variant while discarding the other.

## Current state (what exists today, after the per-SoC design)

- `modelRelativePath(entry)` (`src/local-llm/catalog.ts:370-372`) is **deliberately
  variant-independent** — `models/<id>/model.litertlm` — so the worker (no `localStorage`, no variant
  awareness) always loads a fixed path regardless of which artifact was fetched. This is exactly the
  design this spec changes.
- `selectArtifact(entry, deviceSoc, preferHardware)` (`src/local-llm/select-variant.ts:30-60`) already
  returns a `soc: "portable" | string` discriminator (`"portable"` or e.g. `"qualcomm-sm8750"`) — the
  natural per-device slot key. A given device only ever resolves to at most two live slots: `portable`
  and the one hardware variant that matches its SoC.
- `LocalModelSection.tsx` bookkeeping is per **model id** only: `OnDiskRecord {downloadedSha256, soc}`
  in `localStorage` (`pidroid:localModel:onDisk:<id>`, written in `verifyDownloadedFile`), a verify
  flag keyed `entry.id:sha256`, and an `activeDownloadStorageKey` reattach mapping.
  `handlePreferHardwareToggle` (~line 818) always calls `redownloadEntry` when
  `needsRedownload(onDiskRecord, preferred)` is true — which today is *every* toggle between two
  already-downloaded variants, since only one can be on disk at a time.
- Re-download is already fail-closed **by construction**: every `startDownload` targets a temp path
  and only atomically `renameTo`s onto the fixed final path once complete
  (`DownloaderPlugin.kt:100-129`). The old file is untouched for the full duration of a re-download.
  This mechanism is preserved as-is per slot — it's what already guarantees a hash-changed redownload
  never orphans a stale copy at the *same* slot.
- No cleanup exists today for a download whose catalog entry has been removed entirely — the file
  just sits in `getExternalFilesDir(null)/downloads/models/<id>/` forever.
- The native `tauri-plugin-file-downloader` plugin has no directory-listing or delete-by-arbitrary-path
  command. Deletion only happens via `removeDownload(downloadId)` against a `DownloadManager` row
  (`DownloaderPlugin.kt:236-305`). `listDownloads()` returns **every** `DownloadManager` row
  (regardless of which catalog currently exists) with `absolutePath` once complete
  (`DownloaderPlugin.kt:208-217`) — this is enough to build orphan cleanup entirely in TS, no native
  changes needed.

## Architecture

### 1. Slot-keyed storage path (`src/local-llm/catalog.ts`)

`modelRelativePath(entry, soc)` takes the resolved artifact's `soc` and returns
`models/<id>/<sanitizedSoc>/model.litertlm`. `soc` values are catalog-authored (`"portable"` or
`"<vendor>-<sku>"`, already word-chars-and-dashes only per the per-SoC design's `parseVariant`), but
sanitize defensively (strip anything outside `[a-z0-9-]`) before interpolating into a path — belt and
suspenders, not a new trust boundary: the existing Kotlin canonical-containment check
(`DownloaderPlugin.kt:155-163`) still independently rejects any path that resolves outside the
downloads root.

Every call site that builds this path (`LocalModelSection.tsx`, `local-model-provider.ts`) now needs
the resolved artifact's `soc` in hand, not just the entry — see §3.

### 2. Per-slot bookkeeping (`LocalModelSection.tsx`)

Rekey the existing `localStorage` helpers from per-`id` to per-`(id, soc)`:

- `OnDiskRecord` → `pidroid:localModel:onDisk:<id>:<soc>` (dropping the redundant `soc` field from
  the record body, since it's now in the key).
- Verify flag → `entry.id:<soc>:<sha256>`.
- `activeDownloadStorageKey` → `<id>:<soc>`.

`entryStates` (the in-memory `Record<string, EntryState>`) becomes keyed by `${id}:${soc}` instead of
`id`. Each catalog entry now renders up to two rows: `portable`, and — only when the device resolves
one — the matching hardware slot. `needsRedownload(slotRecord, preferred)` keeps its existing
hash-comparison shape, just scoped to the one slot being checked instead of the model's single record.

### 3. Instant switch when both slots exist

`handlePreferHardwareToggle` still persists the setting via RPC first. For each pinned entry it then
resolves the target slot via `selectArtifact` and checks that slot's on-disk record:

- **Record present, hash matches catalog** → no download. Just mark that slot active and call
  `unloadModel()` (the native engine still needs to reload from the new path — this call already
  exists for the "swap happened" case and is repurposed here for "swap to something already on
  disk").
- **Record missing or hash stale** → `redownloadEntry` for that slot only, unchanged mechanics
  (temp path + atomic rename onto that slot's fixed path).

The worker (`local-model-provider.ts`) currently resolves a plain `modelRelativePath(entry)` with no
variant awareness (`ensureModelLoaded`, line 267-273). It needs to resolve the same slot the UI is
showing as active. Mirror `preferHardwareAcceleratedModels` + the cached `deviceSoc` into the worker
the same one-shot cross-realm way `setLlmActiveProvider` is mirrored today (see
`docs/architecture/local-llm.md` and `AGENTS.md`'s note on that call running main-thread-only), so
`ensureModelLoaded` calls the same `selectArtifact()` to get `soc` and build `modelPath`. This keeps
`selectArtifact` the single source of truth for slot selection on both sides of the worker boundary —
no new duplicated matching logic.

### 4. Per-variant manual delete

Each rendered slot row gets its own delete action. It calls the existing `removeDownload(downloadId)`
for that slot's row, then clears only that slot's `localStorage` keys (on-disk record + verify flag +
active-download mapping). The other variant's row/state is untouched. If the deleted slot happens to
be the currently-active one, the row simply returns to "not downloaded" — same as today's single-slot
delete behavior, just scoped.

### 5. Startup orphan sweep (no native plugin changes)

`LocalModelSection` already calls `listDownloads()` unconditionally on mount to reconcile UI state
(doc comment at line 34). Extend that same pass: for every **completed** row, parse `(id, soc)` out of
its `absolutePath` (inverse of `modelRelativePath`). A row is orphaned when either:

- `id` is no longer present in `LOCAL_MODEL_CATALOG`, or
- `soc` is neither `"portable"` nor the `soc` of any currently-pinned `entry.variants[]` for that
  `id` (covers a specific hardware variant being de-pinned/removed while the model itself stays).

A row whose `absolutePath` doesn't even fit the new `models/<id>/<soc>/model.litertlm` shape (e.g. an
old pre-this-spec fixed-path download, `models/<id>/model.litertlm`, missing the `soc` segment
entirely) is also treated as orphaned by the same rule — it can't be parsed into a valid slot, so
nothing can select it either.

For each orphaned row, call `removeDownload(row.downloadId)` and clear any matching `localStorage`
keys (even if no row was found for a stale key — e.g. the row was already removed by some other
path — so bookkeeping doesn't accumulate cruft independently of files). This is best-effort and
non-blocking: a failed delete is surfaced the same way `listDownloads()` failures already degrade
gracefully (doesn't block rendering the rest of the model list), and is retried on the next mount
since the row/state simply remains classified as orphaned.

This sweep is the *only* new cleanup mechanism. The hash-changed-redownload case needs no extra
handling — the existing atomic-rename-onto-a-fixed-slot-path already guarantees no orphan is ever
created there, since old and new content share the same destination.

## Data flow (toggle with both variants already downloaded)

```
Settings toggle OFF->ON ──RPC──> worker persists preferHardwareAcceleratedModels=true
LocalModelSection: selectArtifact(gemma, soc, true) -> {soc:"qualcomm-sm8750", sha256:...}
  readOnDiskRecord(gemma.id, "qualcomm-sm8750") -> {downloadedSha256: <matches>}
  -> no download. mark slot active, call unloadModel()
worker mirror picks up preferHardwareAcceleratedModels=true + cached deviceSoc
  ensureModelLoaded: selectArtifact(...) -> same slot -> modelPath = models/gemma-4-e2b-it/qualcomm-sm8750/model.litertlm
  load_model(modelPath, "auto")
```

## Error handling

- Orphan-sweep deletion failures: logged/surfaced non-fatally, retried on next mount — never blocks
  the model list from rendering.
- Slot resolution finding no on-disk record and no valid selectable artifact (e.g. device has no
  matching hardware variant) behaves exactly as `selectArtifact` already does — falls back to
  portable, per the per-SoC design. No new fallback logic.
- A redownload failure on a switch still reverts that slot to its previous `ready` state (existing
  fail-closed-by-construction behavior, scoped to the one slot being redownloaded) rather than losing
  the other, untouched slot.

## Testing

- **Unit (vitest):** `modelRelativePath(entry, soc)` path construction + sanitization; per-slot
  `needsRedownload`; the orphan-classification function in isolation (rows + a catalog snapshot →
  orphan list), covering: model removed, single variant removed while model remains, nothing
  removed (no false positives).
- **Playwright E2E:** toggle back and forth with both variants pre-downloaded (mocked
  file-downloader/local-llm plugin IPC) — assert the second toggle triggers **no** download call and
  switches instantly; per-variant delete removes only that row's state, leaving the other `ready`.
- **Journey test:** download/switch variants in Settings, then send a message in Chat and assert the
  variant actually loaded (via the mocked `load_model` call's `modelPath`) matches the one last
  selected in Settings — a Settings-tab action affecting Chat-tab model-loading behavior.
- **Android emulator:** required — this touches worker-side path resolution
  (`local-model-provider.ts`) and real Tauri IPC/file-downloader behavior end to end.

## Rollout

No user-visible change until a user has both a portable and a hardware-accelerated variant
downloaded for the same model — a strict superset of existing behavior otherwise. No migration needed
for existing single-slot downloads: on first load after this ships, the old fixed-path file simply
won't match either new slot path, so it's picked up and removed by the orphan sweep (§5) as an
implicit form of "id resolves, but no soc slot matches" — this is worth calling out explicitly to the
implementer, since it means every existing download gets redownloaded once into its new slot on
upgrade. That one-time cost is accepted as reasonable for a still-early/opt-in feature
(`preferHardwareAcceleratedModels` defaults off).
