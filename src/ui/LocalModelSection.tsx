/**
 * Settings "Local model" section — download, verify, delete, and monitor
 * on-device LiteRT-LM models from `LOCAL_MODEL_CATALOG` (Task 6).
 *
 * All logic lives in this one component (per the brief: "no new abstraction
 * layers") and talks directly to the two guest-js plugins:
 *   - `@pidroid/plugin-file-downloader` (start/watch/list/cancel/remove +
 *     sha256 + downloads root)
 *   - `@pidroid/plugin-local-llm` (`status()`, `unloadModel()`, `getDeviceSoc()`
 *     — this section never calls `plugin:local-llm|generate` directly, that's
 *     the worker-side `pidroid-local` provider's job (see
 *     `src/extensions-default/local-model-provider.ts`). It DOES trigger an
 *     explicit `load_model` via the "Load now" button (Pi RPC
 *     `load_local_model` -> that provider's `loadEntryNow`), deliberately —
 *     see docs/superpowers/specs/2026-07-31-mtp-force-setting-design.md for
 *     why: surfacing detected MTP support and forced-mode load failures in
 *     Settings without waiting for a chat turn)
 * plus `src/lib/auth.ts`'s Stronghold-backed `setCredential`/`getCredential`/
 * `removeCredential` for the Hugging Face token (provider id `"huggingface"`
 * — a download-time credential, NOT an LLM-provider API key; see that
 * module's doc comment for why the two are deliberately kept separate).
 *
 * Per-SoC variant selection (Task 7 of
 * docs/superpowers/plans/2026-07-25-per-soc-model-selection.md): downloads
 * are resolved via `selectArtifact(entry, deviceSoc, preferHardware)`
 * (`../local-llm/select-variant`), NOT `entry.url`/`entry.sha256` directly —
 * `preferHardware` is the `preferHardwareAcceleratedModels` app setting, read
 * (and written, on toggle) through the Pi RPC `client` prop, never
 * `localStorage` (that's reserved for the UI-only "what's actually on disk"
 * bookkeeping — see `local-model-download-selection.ts`'s doc comment). Each
 * variant gets its OWN on-disk destination — `modelRelativePath(entry, soc)`
 * (`../local-llm/catalog`) — so a device can keep the portable AND a
 * hardware-optimized build downloaded at the same time; see
 * docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md.
 *
 * Platform guard: both plugins are Android-only for real work (desktop
 * Rust stubs return `UNSUPPORTED_PLATFORM: ...`, see `desktop.rs` in each
 * plugin crate) except `local-llm|status`/`get_device_soc` and
 * `file-downloader|get_downloads_root`/`sha256`, which the desktop stubs
 * implement for real. `listDownloads()` is called unconditionally on mount
 * anyway (to re-attach in-flight downloads), so it doubles as the platform
 * probe: if it rejects at all — expected case is the desktop stub's
 * `UNSUPPORTED_PLATFORM: ...` message, but any other rejection is treated
 * identically — the section renders a single "Android only" notice (with
 * the raw error message for diagnosis) instead of the per-model rows, and
 * never calls any other plugin command that would also fail. No
 * `platform_info`-style helper exists elsewhere in the codebase to reuse
 * (checked), so this is the section's own minimal probe rather than a new
 * shared abstraction.
 */
import { useEffect, useState } from "react";
import {
  startDownload,
  watchDownload,
  listDownloads,
  cancelDownload,
  removeDownload,
  forceResume,
  forceRestart,
  pauseDownload,
  unpauseDownload,
  sha256,
  promoteStagedFile,
  getDownloadsRoot,
  type DownloadEntry,
  type DownloadEvent,
} from "@pidroid/plugin-file-downloader";
import { status as getLocalLlmStatus, unloadModel, getDeviceSoc } from "@pidroid/plugin-local-llm";
import {
  LOCAL_MODEL_CATALOG,
  isPinned,
  modelRelativePath,
  stagedUpdateRelativePath,
  runtimeForSlot,
  backendsForSlot,
  hasLlamaCppSlot,
  type LocalModelEntry,
  type LocalLlmRuntime,
  type LocalLlmBackend,
} from "../local-llm/catalog";
import { selectArtifact, type DeviceSoc, type ResolvedArtifact } from "../local-llm/select-variant";
import { classifyOnDiskArtifact, candidateSlots, type OnDiskRecord } from "./local-model-download-selection";
import { findOrphanedDownloads, isKnownCatalogSlot } from "../local-llm/orphan-sweep";
import { getCredential, setCredential, removeCredential } from "../lib/auth";

import {
  getConstrainedDecodingMode,
  setConstrainedDecodingMode,
  type ConstrainedDecodingMode,
  getSpeculativeDecodingMode,
  setSpeculativeDecodingMode,
  type SpeculativeDecodingMode,
} from "../lib/local-llm-settings";
import type { PiRpcClient } from "../pi-rpc/client";

/** Composes the `entryStates` / render key for one variant slot of one
 * catalog entry. Two slots (portable + a hardware variant) can now be
 * tracked independently for the same entry, so `entry.id` alone is no
 * longer a unique key. */
function slotKey(entryId: string, soc: string): string {
  return `${entryId}:${soc}`;
}

export interface LocalModelSectionProps {
  /**
   * Optional so the section still renders in isolation (unit tests, and any
   * caller that only wants the download UI). Without it the constrained-decoding
   * control still persists locally; it just cannot push to the worker.
   */
  client?: PiRpcClient;
  /**
   * Reports the set of catalog ids currently in the "ready" (downloaded +
   * verified) state, called whenever it changes. This is the ONLY place that
   * download/verification state exists — `entryStates` below is local to this
   * component — so `SettingsView`'s Active Model picker (a sibling section,
   * not a descendant) has no other way to know which `pidroid-local` models
   * are actually usable. Optional so this section keeps working standalone
   * (unit tests, Storybook-style usage) without a parent that cares.
   */
  onReadyModelIdsChange?: (ids: ReadonlySet<string>) => void;
}

/** Hugging Face token is stored under this Stronghold provider slot — a
 * download-time credential (Authorization header for gated repos), not an
 * LLM-provider API key. See the module doc comment above. */
const HF_CREDENTIAL_PROVIDER = "huggingface";

type LocalLlmStatus = Awaited<ReturnType<typeof getLocalLlmStatus>>;

/** Narrowed catalog entry with all network-derived fields guaranteed
 * non-null — the same shape `isPinned` narrows to. Named locally for
 * readability at call sites below. */
type PinnedModelEntry = LocalModelEntry & {
  pinned: true;
  url: string;
  fileName: string;
  sizeBytes: number;
  sha256: string;
};

/** Per-entry runtime state driving the UI. Not persisted (except the
 * "verified" flag, see `readVerifiedAbsolutePath`/`writeVerifiedFlag` below)
 * — rebuilt on every mount from `listDownloads()` + localStorage. `notice` is
 * carried on every variant (not just "idle") so a transient error (e.g. a
 * failed Delete) can be shown without discarding the state it happened in. */
/** The in-progress sub-states a "downloading" row can be in — everything
 * but "running"/"queued" is DownloaderPlugin.kt's own classification (see
 * its `classifyStatus` doc comment), not something this component
 * interprets itself. */
type DownloadingSubState = "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "paused";

/**
 * The four "update" states below (`update-available`, `updating`, `promoting`,
 * and `ready` reached back from them) are the stale-artifact update flow. Its
 * governing rule: THE ARTIFACT ALREADY ON DISK STAYS USABLE THROUGHOUT. A
 * device that is offline, on metered data, or short on storage must keep
 * loading and generating with what it already has, so an available update is
 * never allowed to demote a slot to "not downloaded", never deletes anything,
 * and never starts on its own.
 *
 * `downloadId`/`absolutePath` on all three carry the CURRENT (old, still-live)
 * artifact — the row that owns the artifact path for Delete's sake, and the
 * path the engine loads. The in-flight replacement is tracked separately as
 * `updateDownloadId`, so reverting a failed update is a plain status change
 * with no data to reconstruct.
 */
type EntryRuntimeState =
  | { status: "idle"; notice?: string }
  | { status: "downloading"; downloadId: number; downloadState: DownloadingSubState; bytesDownloaded: number; totalBytes: number; notice?: string }
  | { status: "verifying"; downloadId: number; notice?: string }
  | { status: "ready"; downloadId: number; absolutePath: string; notice?: string }
  /** On disk and loadable, but built from a sha256 the catalog no longer pins. */
  | { status: "update-available"; downloadId: number; absolutePath: string; notice?: string }
  /** Replacement downloading to the staging path; the old file is still live. */
  | {
      status: "updating";
      downloadId: number;
      absolutePath: string;
      updateDownloadId: number;
      bytesDownloaded: number;
      totalBytes: number;
      notice?: string;
    }
  /** Replacement fully downloaded; hashing it and (on a match) swapping it in. */
  | { status: "promoting"; downloadId: number; absolutePath: string; updateDownloadId: number; notice?: string };

const IDLE_STATE: EntryRuntimeState = { status: "idle" };

/** The statuses in which a verified artifact for the slot is present on disk
 * and loadable right now. Everything user-facing that used to test
 * `status === "ready"` — the Active Model picker's readiness signal, the
 * "Load now" button, the active-backend badge — must test THIS instead:
 * treating an updatable slot as unusable would break the working model the
 * whole flow exists to protect. */
const USABLE_STATUSES: ReadonlySet<EntryRuntimeState["status"]> = new Set([
  "ready",
  "update-available",
  "updating",
  "promoting",
]);

/** Whether a slot currently has a usable artifact on disk — see `USABLE_STATUSES`. */
function isSlotUsable(state: EntryRuntimeState | undefined): boolean {
  return state !== undefined && USABLE_STATUSES.has(state.status);
}

/** The subset of `EntryRuntimeState` an update can start from or revert to:
 * a slot with a live artifact and no update in flight. */
type UpdatableSlotState = Extract<EntryRuntimeState, { status: "ready" | "update-available" }>;

/** Placeholder downloadId used for the brief instant between "Download"
 * being clicked and `startDownload`'s promise resolving with the real id. A
 * wire `DownloadEvent` can legitimately arrive first (it carries its own
 * real `downloadId`), in which case the resolved-promise handler must NOT
 * clobber that already-more-current state — see `startEntryDownload`. */
const PENDING_DOWNLOAD_ID = -1;

/** Composes the absolute path a catalog entry's file lives/will live at,
 * duplicating `joinDownloadsPath` from `src/extensions-default/local-model-provider.ts`
 * (a one-line pure function, not exported there) — same
 * intentional-duplication rationale that file's own doc comment gives for
 * hand-rolling the plugin command shapes: this is UI code with no reason to
 * import from the worker-only provider module. */
function joinDownloadsPath(downloadsRoot: string, relativePath: string): string {
  return `${downloadsRoot.replace(/\/+$/, "")}/${relativePath}`;
}

/**
 * Per-model build label (Task 8, per-SoC model selection): turns a
 * `ResolvedArtifact.soc` value into the text shown in the
 * `data-testid="model-build-<id>"` span. `"portable"` (the sentinel
 * `selectArtifact` returns whenever no hardware-specific variant applies —
 * see `../local-llm/select-variant`) gets its own explicit message; every
 * other value is a normalized `"<vendor>-<code...>"` string (e.g.
 * `"google-tensor-g5"`, see `LocalModelVariant.soc` in `../local-llm/catalog`)
 * — the vendor segment is dropped (redundant once the SoC-specific token
 * follows it) and the remaining hyphen-separated segments are title-cased,
 * e.g. `"google-tensor-g5"` -> `"Tensor G5"`.
 */
function formatSocBuildLabel(soc: ResolvedArtifact["soc"]): string {
  if (soc === "portable") return "portable — no optimized build for this device";
  const segments = soc.split("-").slice(1);
  const formatted = segments.map((s) => s.charAt(0).toUpperCase() + s.slice(1)).join(" ");
  return `${formatted} build`;
}

/** Short per-row label for the per-slot render (distinct from
 * `formatSocBuildLabel`, which describes what's CURRENTLY preferred and
 * wrongly implies "no build exists" when reused per-row in the two-slot
 * case — `formatSocBuildLabel("portable")` reads "portable — no optimized
 * build for this device" even on a row rendered directly above a row that
 * proves a hardware build DOES exist). `"portable"` -> `"Portable"`;
 * `"google-tensor-g5"` -> `"Tensor G5"`. */
function formatSlotRowLabel(soc: string): string {
  if (soc === "portable") return "Portable";
  const segments = soc.split("-").slice(1);
  return segments.map((s) => s.charAt(0).toUpperCase() + s.slice(1)).join(" ");
}

/**
 * Task 9 (Settings UI for the llama.cpp runtime): the row's backend-hint
 * label — deliberately runtime-scoped, NOT a bare `entry.backends.join(...)`.
 * `LocalModelEntry.backends`'s own doc comment already says it's LiteRT-LM's
 * automatic NPU→GPU→CPU fallback order — a `llama-cpp` variant's plugin
 * build (Task 5/6 of the llama.cpp plan) only implements CPU inference on
 * Android today, so trusting that field for a llama-cpp slot risks showing
 * "GPU" for a runtime that cannot run on one. That would be a lie a user
 * could act on (e.g. assuming a battery/thermal budget that doesn't apply),
 * so this hardcodes the llama-cpp case instead of reading the catalog at
 * all. `runtime` here is the SLOT's own runtime (`runtimeForSlot`), not
 * necessarily the parent entry's — see that function's doc comment for why
 * a variant can differ from its parent.
 */
function formatBackendsLabel(runtime: LocalLlmRuntime, backends: LocalLlmBackend[]): string {
  if (runtime === "llama-cpp") return "CPU-only on Android";
  return backends.map((b) => b.toUpperCase()).join(" / ");
}

/**
 * Whether the global constrained-decoding setting can reach a llama.cpp decode
 * at all. Computed once at module scope because `LOCAL_MODEL_CATALOG` is
 * static — it never changes at runtime (same reasoning as the other
 * catalog-derived constants in this file).
 */
const LLAMA_CPP_REACHABLE = hasLlamaCppSlot(LOCAL_MODEL_CATALOG);

/**
 * Shown before "Always on" can be selected while a llama.cpp slot exists.
 * Exported so a test can assert the user is told what actually happens
 * (process termination) rather than something recoverable-sounding — the exact
 * defect this replaced ("turn it off if tool calls misbehave").
 */
export const ALWAYS_ON_CONFIRM_MESSAGE =
  '"Always on" arms llama.cpp\'s grammar sampler for this catalog\'s GGUF models.\n\n' +
  "If a grammar rejects what the model wrote, llama.cpp calls abort() and Android kills the whole " +
  "app process. Not the turn — the app. There is no error message, no crash dialog, and the reply " +
  "in progress is lost.\n\n" +
  "This path has never been exercised on a real device. Turn it on anyway?";

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "unknown size";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unitIndex = 0;
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex++;
  }
  return `${value.toFixed(unitIndex === 0 ? 0 : 1)} ${units[unitIndex]}`;
}

/**
 * Fix round 1 (Task 7, per-SoC variant selection): re-keyed from
 * `entry.id:entry.sha256` to `entry.id:<downloadedSha256>` — `entry.sha256`
 * is only the PORTABLE build's hash; once a hardware-specific variant can be
 * selected (`selectArtifact`), the file actually on disk may have been
 * verified against a different (variant) sha256. Callers now pass whichever
 * sha256 the on-disk file was verified against explicitly, so the key still
 * auto-invalidates on any hash change (catalog update OR a variant
 * re-download) exactly as before.
 */
function verifiedStorageKey(entryId: string, sha256Hex: string): string {
  return `pidroid:localModel:verified:${entryId}:${sha256Hex}`;
}

/** Reads the "this file was hashed once and matched" flag written by
 * `verifyDownloadedFile` below. Keyed by entry id + the sha256 it was
 * verified against, so a catalog/variant change (new sha256 for the same
 * id) invalidates any stale flag automatically — the old key simply stops
 * being read. */
function readVerifiedAbsolutePath(entryId: string, sha256Hex: string): string | null {
  try {
    const raw = localStorage.getItem(verifiedStorageKey(entryId, sha256Hex));
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (parsed && typeof parsed === "object" && typeof (parsed as { absolutePath?: unknown }).absolutePath === "string") {
      return (parsed as { absolutePath: string }).absolutePath;
    }
    return null;
  } catch {
    return null;
  }
}

function writeVerifiedFlag(entryId: string, sha256Hex: string, absolutePath: string): void {
  try {
    localStorage.setItem(verifiedStorageKey(entryId, sha256Hex), JSON.stringify({ absolutePath }));
  } catch {
    // Best-effort — localStorage may be unavailable/full; a missing flag
    // just means the next mount re-hashes once instead of skipping it.
  }
}

function clearVerifiedFlag(entryId: string, sha256Hex: string): void {
  try {
    localStorage.removeItem(verifiedStorageKey(entryId, sha256Hex));
  } catch {
    // Best-effort, see writeVerifiedFlag.
  }
}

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
 *
 * The `OnDiskRecord` type itself is imported from
 * `./local-model-download-selection` (single source of truth — this module
 * used to redeclare an identical local interface).
 */
/** Shared as named constants (not just inline template literals) between
 * `onDiskRecordStorageKey`/`activeDownloadStorageKey` below and
 * `sweepStaleLocalStorageSlots`'s independent `localStorage` scan (fix round
 * 2, whole-branch review finding #7) so the sweep's key-prefix matching
 * can't silently drift from the read/write helpers'. */
const ONDISK_KEY_PREFIX = "pidroid:localModel:onDisk:";
const ACTIVE_DOWNLOAD_KEY_PREFIX = "pidroid:localModel:activeDownload:";
/**
 * In-flight STAGED UPDATE download id for a slot — deliberately its own key
 * space rather than a second meaning for `activeDownload:`.
 *
 * Two reasons. It has to coexist: a slot with an update in flight has a live
 * artifact AND a live download at the same time, which `activeDownload:`
 * (whose whole contract is "this slot's file is not there yet") cannot
 * represent. And its persisted VALUE shape is identical (a bare id string), so
 * overloading the existing key would have made an old value silently readable
 * as a new-meaning one across an app update — the "persistence cycle gap" bug
 * shape AGENTS.md records for this branch. A new prefix cannot be misread: an
 * app that predates it simply has no such keys.
 */
const ACTIVE_UPDATE_KEY_PREFIX = "pidroid:localModel:activeUpdate:";

function onDiskRecordStorageKey(entryId: string, soc: string): string {
  return `${ONDISK_KEY_PREFIX}${entryId}:${soc}`;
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

/**
 * Fix round 1 (CRITICAL, coordinator review): the Kotlin downloader
 * (`DownloaderPlugin.kt`'s `cursorToEntry`) only populates `absolutePath` on
 * a `listDownloads()` row when `status == "complete"` — the wire type is
 * `Option<String>`, always `None` for `running`/`paused`/`failed` rows. That
 * means the boot-time reconstruction can NEVER correlate an in-flight or
 * failed download back to its catalog entry by `absolutePath` alone (the
 * running/paused/failed branches that used to try that were dead code: no
 * row ever matches). The fix is this persisted `entry.id -> downloadId`
 * mapping, written once `startDownload()` resolves with a real id and read
 * back on mount — `listDownloads()` rows always carry `downloadId`
 * regardless of status, so looking a row up BY id (not by path) works for
 * every status. Cleared whenever a download reaches a terminal state
 * (complete, failed-after-notice-shown, cancelled, deleted) so a finished
 * download doesn't keep re-triggering the reattach path forever.
 */
function activeDownloadStorageKey(entryId: string, soc: string): string {
  return `${ACTIVE_DOWNLOAD_KEY_PREFIX}${entryId}:${soc}`;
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

/** Same `entry.id -> downloadId` mapping shape as `activeDownloadStorageKey`
 * above, and for the same reason (a `listDownloads()` row only carries
 * `absolutePath` once it is complete, so an in-flight row can only be found by
 * id), but for the STAGED UPDATE download — see `ACTIVE_UPDATE_KEY_PREFIX`.
 *
 * Deliberately NOT cleared when the staged download reports "complete", unlike
 * its `activeDownload:` counterpart: at that point the file is downloaded but
 * not yet verified or promoted, and the mapping is the only thing that lets a
 * boot after a kill/restart in that window pick the work back up instead of
 * stranding a fully-downloaded update on disk. It is cleared on every genuinely
 * terminal outcome (promoted, hash mismatch, failed, cancelled, superseded). */
function activeUpdateStorageKey(entryId: string, soc: string): string {
  return `${ACTIVE_UPDATE_KEY_PREFIX}${entryId}:${soc}`;
}

function readActiveUpdateId(entryId: string, soc: string): number | null {
  try {
    const raw = localStorage.getItem(activeUpdateStorageKey(entryId, soc));
    if (!raw) return null;
    const parsed = Number(raw);
    return Number.isFinite(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

function writeActiveUpdateId(entryId: string, soc: string, downloadId: number): void {
  try {
    localStorage.setItem(activeUpdateStorageKey(entryId, soc), String(downloadId));
  } catch {
    // Best-effort, see writeActiveDownloadId.
  }
}

function clearActiveUpdateId(entryId: string, soc: string): void {
  try {
    localStorage.removeItem(activeUpdateStorageKey(entryId, soc));
  } catch {
    // Best-effort, see writeActiveDownloadId.
  }
}

/** Parses an `onDisk`/`activeDownload` `localStorage` key back into its
 * `(entryId, soc)` slot, given the key's own prefix. `entryId` is a plain
 * catalog id string with no colons, so splitting on the LAST `:` (not the
 * first) is what correctly separates it from `soc` — mirrors
 * `onDiskRecordStorageKey`/`activeDownloadStorageKey`'s
 * `${prefix}${entryId}:${soc}` construction. Returns `null` for a key that
 * doesn't start with `prefix` at all, or has no `:` past the prefix (should
 * never happen for a key this module itself wrote, but a foreign/corrupt key
 * must not crash the sweep). */
function parseSlotStorageKey(key: string, prefix: string): { entryId: string; soc: string } | null {
  if (!key.startsWith(prefix)) return null;
  const rest = key.slice(prefix.length);
  const separatorIndex = rest.lastIndexOf(":");
  if (separatorIndex <= 0) return null;
  return { entryId: rest.slice(0, separatorIndex), soc: rest.slice(separatorIndex + 1) };
}

/**
 * Second, independent pass of the startup sweep (design spec §5, fix round 2
 * — whole-branch review finding #7): `findOrphanedDownloads` above only
 * clears `onDisk`/`activeDownload`/`activeUpdate` bookkeeping for orphans it found IN
 * `listDownloads()`'s results, so a key can go stale independently of that
 * — e.g. the download row was already removed through some other path — and
 * would otherwise accumulate cruft in `localStorage` forever. This scans
 * `localStorage` itself (no plugin/IPC calls, so no `listDownloads()` row
 * needs to exist) for every `onDisk`/`activeDownload` key, and removes any
 * whose `(entryId, soc)` no longer resolves to a real, currently-selectable
 * catalog slot (`isKnownCatalogSlot`, `../local-llm/orphan-sweep` — the same
 * validity rule `findOrphanedDownloads` uses).
 *
 * Deliberately does NOT touch `verified:*` keys — those are keyed by
 * `entryId:sha256`, not `entryId:soc` (see `verifiedStorageKey`), and a
 * stale verified flag is harmless: it just means a future re-verify hashes
 * the file once instead of trusting a flag that will never match anyway.
 *
 * Collects every stale key before removing any of them — mutating
 * `localStorage` (which `removeItem` does) while iterating it by numeric
 * index would shift the indices of the keys not yet visited.
 */
function sweepStaleLocalStorageSlots(): void {
  try {
    const staleKeys: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i);
      if (!key) continue;
      const prefix = key.startsWith(ONDISK_KEY_PREFIX)
        ? ONDISK_KEY_PREFIX
        : key.startsWith(ACTIVE_DOWNLOAD_KEY_PREFIX)
          ? ACTIVE_DOWNLOAD_KEY_PREFIX
          : key.startsWith(ACTIVE_UPDATE_KEY_PREFIX)
            ? ACTIVE_UPDATE_KEY_PREFIX
            : null;
      if (!prefix) continue;
      const parsed = parseSlotStorageKey(key, prefix);
      if (!parsed || !isKnownCatalogSlot(parsed.entryId, parsed.soc, LOCAL_MODEL_CATALOG)) {
        staleKeys.push(key);
      }
    }
    for (const key of staleKeys) localStorage.removeItem(key);
  } catch {
    // Best-effort — see writeVerifiedFlag's doc comment; localStorage may be
    // unavailable, in which case there's nothing to sweep anyway.
  }
}

export function LocalModelSection({ client, onReadyModelIdsChange }: LocalModelSectionProps = {}) {
  /**
   * The constrained-decoding mode, global across both engines. Persisted on
   * this thread and pushed to the worker, which has no localStorage of its own
   * — see `src/lib/local-llm-settings.ts` for why it lives here and not in
   * pi's SettingsManager.
   */
  const [constrainedDecoding, setConstrainedDecodingState] = useState<ConstrainedDecodingMode>(
    () => getConstrainedDecodingMode(),
  );

  function handleConstrainedDecodingChange(mode: ConstrainedDecodingMode) {
    // "Always on" is the one option that can end the process. It flows
    // `constrainedDecodingMode` -> local-model-provider.ts's
    // `constrainedDecoding` request field -> the plugin's
    // `constrained_decoding_enabled_for`, whose `Some("on") => true` arm is the
    // ONLY way a llama.cpp decode arms its grammar sampler now that "auto" is
    // gated off for that runtime. Arming it puts
    // `GGML_ASSERT(!stacks.empty())` on the decode path, and GGML_ASSERT calls
    // abort() — a process kill no `catch_unwind` intercepts and no error
    // message reaches the user.
    //
    // Kept selectable rather than removed for two reasons: it is the correct,
    // harmless setting for a `litert-lm` entry (a different flag entirely,
    // handled in the Kotlin host), and it is the documented opt-in that the
    // on-device testing which RETIRES the llama.cpp gate has to go through
    // (docs/architecture/local-llm.md, "What retires it"). So it is gated by
    // an explicit confirm rather than disabled — same `window.confirm` pattern
    // SessionsView.tsx uses for session deletion — and only when the catalog
    // can actually reach a llama.cpp decode.
    if (mode === "on" && LLAMA_CPP_REACHABLE && !window.confirm(ALWAYS_ON_CONFIRM_MESSAGE)) {
      // Declining leaves BOTH the React state and the persisted value alone,
      // and nothing is pushed to the worker. The displayed option snaps back
      // on its own: the select is CONTROLLED, and React restores a controlled
      // input's DOM value after a change event that did not move state
      // (`restoreControlledState`). Verified by mutation — an explicit
      // `select.value = …` restore here was dead code, so it was removed.
      return;
    }
    setConstrainedDecodingState(mode);
    setConstrainedDecodingMode(mode);
    // Applied immediately rather than on a Save button: this section has no
    // Save of its own (downloads apply as they happen), and the worker's copy
    // is only ever set by this push.
    void client?.setLocalLlmConstrainedDecoding(mode).catch((err: unknown) => {
      console.warn("[pidroid] set_local_llm_constrained_decoding failed:", err);
    });
  }

  const [speculativeDecoding, setSpeculativeDecodingState] = useState<SpeculativeDecodingMode>(
    () => getSpeculativeDecodingMode(),
  );

  function handleSpeculativeDecodingChange(mode: SpeculativeDecodingMode) {
    setSpeculativeDecodingState(mode);
    setSpeculativeDecodingMode(mode);
    void client?.setLocalLlmSpeculativeDecoding(mode).catch((err: unknown) => {
      console.warn("[pidroid] set_local_llm_speculative_decoding failed:", err);
    });
  }

  const [loadNowBusy, setLoadNowBusy] = useState<Record<string, boolean>>({});

  /** `loadEntryNow` (worker-side) always loads the CURRENTLY PREFERRED
   * variant for `entryId` — same `selectArtifact` resolution `resolvePreferred`
   * uses — so any notice from a Load-now attempt belongs on that preferred
   * slot's row. `entryStates` is keyed by `slotKey(entryId, soc)`, not bare
   * `entryId` (per-SoC variant coexistence), so the key must be resolved the
   * same way here. */
  function preferredSlotKey(entryId: string): string | null {
    const entry = LOCAL_MODEL_CATALOG.find((candidate) => candidate.id === entryId);
    if (!entry) return null;
    const preferred = resolvePreferred(entry);
    return preferred ? slotKey(entryId, preferred.soc) : null;
  }

  async function handleLoadNow(entryId: string): Promise<void> {
    setLoadNowBusy((prev) => ({ ...prev, [entryId]: true }));
    try {
      const result = await client?.loadLocalModel(entryId);
      if (result?.ok) {
        try {
          const st = await getLocalLlmStatus();
          setLlmStatus(st);
        } catch {
          // Badge just won't refresh — same best-effort handling as the
          // mount-time status() call above.
        }
        // Drop a stale notice from a previous failed attempt (e.g. an
        // MTP-unsupported failure while forced "On", followed by a switch
        // to "Auto" and a successful Load now) — otherwise the fresh status
        // badge and the old failure notice would both show forever.
        setEntryStates((prev) => {
          const current = prev[entryId];
          if (!current?.notice) return prev;
          const { notice: _drop, ...rest } = current;
          return { ...prev, [entryId]: rest as EntryRuntimeState };
        });
      } else {
        const message = result?.error ?? "Load failed: no response from worker.";
        const key = preferredSlotKey(entryId);
        setEntryStates((prev) => {
          const current = key ? prev[key] : undefined;
          return key && current ? { ...prev, [key]: { ...current, notice: message } } : prev;
        });
      }
    } catch (err) {
      const message = `Load failed: ${err instanceof Error ? err.message : String(err)}`;
      const key = preferredSlotKey(entryId);
      setEntryStates((prev) => {
        const current = key ? prev[key] : undefined;
        return key && current ? { ...prev, [key]: { ...current, notice: message } } : prev;
      });
    } finally {
      setLoadNowBusy((prev) => ({ ...prev, [entryId]: false }));
    }
  }

  /** null = probing, false = confirmed unsupported (desktop), true = confirmed Android. */
  const [platformSupported, setPlatformSupported] = useState<boolean | null>(null);
  const [platformError, setPlatformError] = useState<string>("");
  const [downloadsRoot, setDownloadsRoot] = useState<string>("");
  const [entryStates, setEntryStates] = useState<Record<string, EntryRuntimeState>>({});
  const [llmStatus, setLlmStatus] = useState<LocalLlmStatus | null>(null);

  // ── Per-SoC variant selection (Task 7) ─────────────────────────────────────
  /** `preferHardwareAcceleratedModels` app setting — read via Pi RPC on
   * mount, written via `client.setPreferHardwareAcceleratedModels` on
   * toggle. Defaults OFF (portable), matching the setting's own default. */
  const [preferHardware, setPreferHardware] = useState<boolean>(false);
  /** True while a toggle change's RPC round-trip and any triggered
   * re-downloads are in flight — disables the checkbox so a second toggle
   * can't race the first's re-download loop. */
  const [preferHardwareBusy, setPreferHardwareBusy] = useState<boolean>(false);
  const [hwToggleStatus, setHwToggleStatus] = useState<string>("");
  /** Fetched once via `getDeviceSoc()` and cached — device SoC fields don't
   * change at runtime. `null` until the boot fetch resolves (or on a
   * non-Android/failed fetch, in which case `selectArtifact` always falls
   * back to the portable build). */
  const [deviceSoc, setDeviceSoc] = useState<DeviceSoc | null>(null);

  /** Resolves the preferred artifact (portable or SoC-specific variant) for
   * a catalog entry under the CURRENT `preferHardware`/`deviceSoc` state.
   * `null` only for an unpinned entry (never reached here since every call
   * site below is already gated on `isPinned(entry)`). */
  function resolvePreferred(entry: LocalModelEntry): ResolvedArtifact | null {
    return selectArtifact(entry, deviceSoc, preferHardware);
  }

  // ── Hugging Face token (gated-download credential) ────────────────────────
  const showHfTokenRow = LOCAL_MODEL_CATALOG.some((entry) => entry.requiresHfToken);
  /** In-memory only — never re-rendered into the input; used solely to build
   * the Authorization header for a gated download. */
  const [hfToken, setHfToken] = useState<string | null>(null);
  const [hfTokenSaved, setHfTokenSaved] = useState<boolean>(false);
  const [hfTokenInput, setHfTokenInput] = useState<string>("");
  const [hfTokenStatus, setHfTokenStatus] = useState<string>("");

  /**
   * Verifies a just-completed download's sha256 against `preferred` (the
   * `selectArtifact` result the download was started for — portable or a
   * SoC-specific variant; NOT necessarily `entry.sha256`, which is only the
   * portable build's hash), once. On match: persists the verified flag +
   * the on-disk record for this SLOT (`{downloadedSha256}`, keyed by
   * `(entry.id, soc)` — see `OnDiskRecord` in `./local-model-download-selection`
   * — and read by the toggle handler's `needsRedownload` check) and flips
   * the entry to "ready". On mismatch: deletes the corrupt file via
   * `removeDownload` and reverts to "idle" with a retry notice — never
   * leaves a corrupt file registered as ready.
   *
   * Only ever runs for a FRESH (first-time) download of a slot, so deleting on
   * a mismatch is safe here: there was nothing on disk for this slot before,
   * and the bytes that just arrived provably are not the artifact. Replacing an
   * artifact that already exists never comes through this function — that is
   * `startSlotUpdate`/`verifyAndPromoteStagedUpdate`'s staged, verify-then-swap
   * path, which cannot delete anything the user still depends on. Re-checking a
   * file left by a PREVIOUS session is `reverifyOnDiskFile` below, which
   * compares against a different expectation for the same reason.
   */
  async function verifyDownloadedFile(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    downloadId: number,
    absolutePath: string,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    try {
      const { hex } = await sha256(absolutePath);
      if (hex.toLowerCase() === preferred.sha256.toLowerCase()) {
        writeVerifiedFlag(entry.id, preferred.sha256, absolutePath);
        writeOnDiskRecord(entry.id, preferred.soc, { downloadedSha256: preferred.sha256 });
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

  /** Shared handler for both `startDownload`'s onEvent callback and a
   * re-attached `watchDownload`'s onEvent callback — same wire shape either
   * way (`DownloadEvent`). `preferred` is the artifact this particular
   * download was started for (see `verifyDownloadedFile`'s doc comment).
   *
   * FRESH downloads only (a slot with nothing usable on disk). A download that
   * REPLACES a live artifact goes through `handleUpdateDownloadEvent` instead:
   * its failure path must revert to the still-usable old state rather than to
   * "idle", and its completion path must verify-then-promote rather than
   * accept a swap that already happened.
   *
   * That "fresh only" contract is why there is no `previousReadyState`
   * parameter here any more. It used to exist (fix round 1, Task 7 review) so
   * that a failed REPLACEMENT download could revert to the "ready" state (old
   * `downloadId`/`absolutePath`) it was replacing instead of to a bare "idle" —
   * honest, because the file-downloader plugin never touches the fixed
   * destination until DownloadManager itself reports the transfer complete
   * (DownloaderPlugin.kt's TEMP_SUFFIX scheme), so a "failed" event means the
   * OLD file is still fully intact and usable. Its only caller was
   * `redownloadEntry`, which the staged-update flow replaces; that same
   * revert-to-the-still-live-state obligation now lives in
   * `handleUpdateDownloadEvent`/`startSlotUpdate`, which thread `current`
   * through every failure path. Every caller reaching THIS function has
   * nothing usable on disk to revert to, so idle-on-failure is correct here.
   *
   * Every non-terminal `event.status` value (`"running"`, `"queued"`,
   * `"retrying"`, `"blocked_metered"`, `"blocked_no_network"`) maps straight
   * into `downloadState` — the plugin has already done all the
   * classification (see DownloaderPlugin.kt's `classifyStatus`), this
   * component just renders it. */
  function handleDownloadEvent(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    event: DownloadEvent,
  ): void {
    const key = slotKey(entry.id, preferred.soc);
    const downloadState = event.status;
    if (downloadState !== "complete" && downloadState !== "failed") {
      setEntryStates((prev) => {
        const cur = prev[key];
        // Staleness guard (whole-branch review finding): this callback
        // stays registered on a download's onEvent channel for as long as
        // the native side keeps delivering to it, which can outlive this
        // handler's original reason for existing — e.g. a user cancels
        // while a concurrent pauseDownload() call is still in flight, and
        // its "paused" event lands on the channel after handleCancel
        // already reset entryStates[key] to idle. Applying it anyway would
        // resurrect a download the user just cancelled. Only apply if the
        // slot is STILL "downloading" for this exact downloadId (or still
        // optimistically PENDING_DOWNLOAD_ID — resume flows reuse the SAME
        // downloadId rather than minting a new one, so an event for the
        // resumed download can legitimately arrive before its own
        // optimistic placeholder gets swapped back to the real id).
        const stillLive =
          !!cur && cur.status === "downloading" && (cur.downloadId === event.downloadId || cur.downloadId === PENDING_DOWNLOAD_ID);
        if (!stillLive) return prev;
        return {
          ...prev,
          [key]: {
            status: "downloading",
            downloadId: event.downloadId,
            downloadState,
            bytesDownloaded: event.bytesDownloaded,
            totalBytes: event.totalBytes,
          },
        };
      });
    } else if (event.status === "complete") {
      clearActiveDownloadId(entry.id, preferred.soc);
      if (!event.absolutePath) {
        setEntryStates((prev) => ({ ...prev, [key]: { status: "idle", notice: "Download completed without a file path" } }));
        return;
      }
      setEntryStates((prev) => ({ ...prev, [key]: { status: "verifying", downloadId: event.downloadId } }));
      void verifyDownloadedFile(entry, preferred, event.downloadId, event.absolutePath);
    } else if (event.status === "failed") {
      clearActiveDownloadId(entry.id, preferred.soc);
      const notice = event.reason ? `Download failed: ${event.reason}` : "Download failed";
      setEntryStates((prev) => ({ ...prev, [key]: { status: "idle", notice } }));
    }
  }

  /**
   * Re-checks a file left on disk by a PREVIOUS session, when no verified flag
   * covers it (first boot after the flag was invalidated, or a download that
   * completed before this bookkeeping existed).
   *
   * `expectedSha256` is the hash the file is expected to HAVE — the on-disk
   * record's, not the catalog's. That distinction is the point: for a stale
   * (re-pinned) slot those two differ, and hashing against the catalog would
   * make every stale file look corrupt and get deleted. Compare against what
   * the file is supposed to be; decide staleness separately, from the record.
   *
   * On match: the file is intact, and `classifyOnDiskArtifact` decides whether
   * it is `ready` or merely `update-available`.
   *
   * On mismatch, the response depends on whether there was a record at all,
   * because that is exactly what makes "corrupt" distinguishable from "stale":
   *  - record present AND the measured hash is not the catalog's either: we
   *    know what this file should hash to, it does not, and it is not the
   *    current build under a stale record. Bit rot, a truncated write, a
   *    foreign file at the path — provably not an artifact worth keeping. Same
   *    corrupt handling as a fresh download's mismatch.
   *  - record present but the measured hash IS the catalog's: not corrupt at
   *    all — the file is the current build and the record is behind. Kept and
   *    the record repaired. See the `matchesCatalog` comment below for the
   *    reachable case that motivates it (fix round 2).
   *  - no record (pre-bookkeeping download): "stale" and "corrupt" are
   *    genuinely indistinguishable, and the two possible mistakes are not
   *    symmetric — wrongly deleting costs the user a multi-gigabyte
   *    re-download they may have no way to repeat, while wrongly keeping costs
   *    them a load error they can act on (Update, or Delete). So the file is
   *    kept, recorded under its MEASURED hash (which makes every later boot's
   *    classification deterministic rather than repeating this guess), and
   *    surfaced as `update-available` — never silently reaped.
   *
   * If `sha256` itself THROWS (a native/IPC failure, which is evidence about
   * the command, not about the file), the slot lands in `update-available`
   * too, NOT `idle` — fix round 1, review Important 1. `idle` renders the
   * Download button, and that button is the one remaining route to the
   * unstaged replace: `startEntryDownload` -> `modelRelativePath` ->
   * `DownloaderPlugin.kt`'s move-onto-the-destination-then-hash order, which
   * is exactly the clobber-a-good-model-then-delete-it outcome this whole
   * feature exists to prevent. A file we could not hash is a file that may
   * still be perfectly good, so offering that button over it is the one thing
   * this state must not do.
   *
   * `update-available` is the truer state anyway, in both directions: a file
   * IS on disk (the `listDownloads()` row that got us here says so), and its
   * relationship to the catalog is unknown, which is precisely what
   * "an update is available" means here. Everything it changes relative to
   * `idle` is a strict improvement — Update instead of Download (staged, so it
   * cannot destroy anything), Delete offered instead of withheld, and the slot
   * reported usable rather than missing. The last of those is the only
   * arguable one: the file may in fact be broken, in which case the engine
   * fails loudly at load time and the user has both controls to hand — versus
   * `idle`, which hides a possibly-working model silently. The "Verification
   * failed: …" notice still tells them what happened.
   */
  async function reverifyOnDiskFile(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    expectedSha256: string | null,
    downloadId: number,
    absolutePath: string,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    try {
      const { hex } = await sha256(absolutePath);
      const measured = hex.toLowerCase();
      // Fix round 2, review: a mismatch against the record proves the file is
      // not what the RECORD says — not that it is worthless. If it is the build
      // the catalog pins right now, it is the most valuable file this slot
      // could possibly hold and the record is simply behind. That state is
      // reachable (a kill mid-promotion, before the record write; a record
      // restored from a backup; a hand-edited localStorage), and condemning it
      // would delete a current artifact on the strength of stale bookkeeping.
      // The measured hash is written over the record below, which repairs it.
      const matchesCatalog = measured === preferred.sha256.toLowerCase();
      if (expectedSha256 !== null && measured !== expectedSha256.toLowerCase() && !matchesCatalog) {
        clearOnDiskRecord(entry.id, preferred.soc);
        let removed = true;
        try {
          await removeDownload(downloadId);
        } catch {
          // Fix round 1, review Important 1 (second site): a swallowed failure
          // here used to be indistinguishable from a successful delete, so the
          // row read "Corrupt download, retry" while the corrupt file was in
          // fact still occupying the destination. `idle` remains the RIGHT
          // state — unlike the `catch` below, this branch has positive proof
          // the file is not the artifact (we know what it should hash to and
          // it does not), so the Download button's unstaged replace has
          // nothing of value to destroy, and re-downloading over it is exactly
          // what the user wants. Only the notice was lying; say so instead.
          removed = false;
        }
        setEntryStates((prev) => ({
          ...prev,
          [key]: {
            status: "idle",
            notice: removed
              ? "Corrupt download, retry"
              : "Corrupt download — the old file could not be removed, but downloading again replaces it",
          },
        }));
        return;
      }
      // Either the file matched its record, or there was no record and we just
      // measured one. Persist both, then classify against the CATALOG.
      writeVerifiedFlag(entry.id, measured, absolutePath);
      writeOnDiskRecord(entry.id, preferred.soc, { downloadedSha256: measured });
      const stale = classifyOnDiskArtifact({ downloadedSha256: measured }, preferred) === "stale";
      setEntryStates((prev) => ({
        ...prev,
        [key]: { status: stale ? "update-available" : "ready", downloadId, absolutePath },
      }));
    } catch (err) {
      // NOT `idle` — see the "If `sha256` itself THROWS" paragraph in this
      // function's doc comment. The file is still on disk and may be fine;
      // `idle` would offer the one button that can overwrite it unstaged.
      setEntryStates((prev) => ({
        ...prev,
        [key]: {
          status: "update-available",
          downloadId,
          absolutePath,
          notice: `Verification failed: ${err instanceof Error ? err.message : String(err)}`,
        },
      }));
    }
  }

  /**
   * Resolves the state for a `listDownloads()` row whose status is "complete"
   * — shared by both reconstruction paths in `boot()` below (the
   * persisted-mapping lookup and the absolutePath-based fallback for entries
   * with no persisted mapping).
   *
   * THE staleness check lives here, because this is the only code path a
   * catalog re-pin can be noticed on: `models/<id>/<soc>/model.gguf` encodes no
   * hash, the download row is unchanged, and the file itself is unchanged, so
   * nothing else about a re-pinned entry looks any different from a current
   * one. `classifyOnDiskArtifact` compares the persisted record against
   * `preferred.sha256` — the hash the CATALOG pins today. Before this, the
   * comparison was `onDiskRecord?.downloadedSha256 ?? preferred.sha256`, i.e.
   * the file against the hash it was last checked against, which can only ever
   * say "matches" and reported every re-pinned entry as `ready` forever.
   *
   * A stale slot still returns a state with the artifact's path and download
   * id: it stays fully loadable, it just also offers an update.
   */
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
      const stale = classifyOnDiskArtifact(onDiskRecord, preferred) === "stale";
      return { status: stale ? "update-available" : "ready", downloadId, absolutePath };
    }
    void reverifyOnDiskFile(entry, preferred, onDiskRecord?.downloadedSha256 ?? null, downloadId, absolutePath);
    return { status: "verifying", downloadId };
  }

  useEffect(() => {
    let cancelled = false;

    async function boot(): Promise<void> {
      // listDownloads() doubles as the platform probe (see doc comment at
      // top of file) — it's needed unconditionally anyway to re-attach any
      // in-flight downloads that survived an app restart.
      let downloads: DownloadEntry[];
      try {
        downloads = await listDownloads();
      } catch (err) {
        if (cancelled) return;
        const message = err instanceof Error ? err.message : String(err);
        // Any listDownloads() rejection renders the same graceful
        // "unsupported" state — the expected case is the desktop stub's
        // UNSUPPORTED_PLATFORM message, but a real (unexpected) Android
        // failure gets the identical safe fallback rather than an uncaught
        // rejection, per the "fail gracefully into visible error text"
        // requirement.
        setPlatformSupported(false);
        setPlatformError(message);
        return;
      }
      if (cancelled) return;
      setPlatformSupported(true);

      // Fetch the hardware-acceleration preference + device SoC up front —
      // both are needed to compute `selectArtifact`'s result (`preferred`)
      // for the boot-time reattach/reconciliation loop below, not just for
      // the toggle UI. Best-effort: a failure here just leaves
      // preferHardwareValue/deviceSocValue at their "always portable"
      // defaults, matching `selectArtifact`'s own "no confident match ->
      // portable" fallback — never a fatal boot error.
      let preferHardwareValue = false;
      try {
        const settings = await client?.getCurrentSettings();
        preferHardwareValue = settings?.preferHardwareAcceleratedModels ?? false;
      } catch {
        // Keep default false.
      }
      let deviceSocValue: DeviceSoc | null = null;
      try {
        deviceSocValue = await getDeviceSoc();
      } catch {
        // Keep default null.
      }
      if (cancelled) return;
      setPreferHardware(preferHardwareValue);
      setDeviceSoc(deviceSocValue);

      let root = "";
      try {
        const res = await getDownloadsRoot();
        root = res.path;
        setDownloadsRoot(root);
      } catch {
        // Shouldn't happen once listDownloads() succeeded, but degrade
        // gracefully — matching/active-badge logic below just finds nothing.
      }
      if (cancelled) return;

      const nextStates: Record<string, EntryRuntimeState> = {};
      for (const entry of LOCAL_MODEL_CATALOG) {
        if (!isPinned(entry)) continue;
        for (const preferred of candidateSlots(entry, deviceSocValue)) {
          const key = slotKey(entry.id, preferred.soc);

          // Primary path: look up this slot's persisted downloadId (fix
          // round 1 — see activeDownloadStorageKey's doc comment). Rows from
          // listDownloads() always carry downloadId regardless of status, so
          // this is the only reliable way to reattach a running/paused/failed
          // download — absolutePath is only ever populated by the Kotlin side
          // once status is "complete".
          const activeId = readActiveDownloadId(entry.id, preferred.soc);
          if (activeId !== null) {
            const row = downloads.find((d) => d.downloadId === activeId);
            if (!row) {
              // The id no longer resolves to any row (removed elsewhere,
              // stale mapping) — drop it and fall through to the
              // absolutePath-based fallback below.
              clearActiveDownloadId(entry.id, preferred.soc);
            } else if (row.status !== "complete" && row.status !== "failed") {
              nextStates[key] = { status: "downloading", downloadId: row.downloadId, downloadState: row.status, bytesDownloaded: row.bytesDownloaded, totalBytes: row.totalBytes };
              watchDownload(row.downloadId, (event) => {
                // Guard against a StrictMode double-invoked effect (or a real
                // unmount) resolving after this run was torn down — without
                // this, a stale reattach could setState on a superseded/gone
                // component instance.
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

          // Fallback: no persisted mapping (or it just resolved to nothing) —
          // reconcile a READY/verifying state via absolutePath, which is the
          // only field Kotlin populates for a "complete" row. This is what
          // lets a download that completed in a previous session (mapping
          // long since cleared, see handleDownloadEvent's "complete" branch)
          // still show up as ready/verifying on a fresh mount.
          //
          // Fix round 1 (Task 7 review): the file-downloader plugin now
          // downloads to a temp path and atomically moves it onto the fixed
          // `modelRelativePath(entry, soc)` destination on completion (see
          // DownloaderPlugin.kt's TEMP_SUFFIX doc comment) — the OLD
          // DownloadManager row from a PRIOR (toggle-triggered) re-download is
          // deliberately never removed (removing it would risk deleting the
          // NEW file a subsequent download already moved into place), so it
          // can still show up here as a second "complete" row reporting the
          // exact same `expectedPath`. `downloads.find()` would pick whichever
          // one the query happens to list first, not necessarily the CURRENT
          // one. Filter to every match and take the one with the HIGHEST
          // downloadId (DownloadManager ids are monotonically increasing) —
          // that is always the most-recently-started download for this fixed
          // path, i.e. the row that's actually still "live" in DownloadManager's
          // own bookkeeping (the older row(s) are harmless orphans: same
          // reported absolutePath, but a stale downloadId nothing else needs).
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
      // Second pass — re-attach a STAGED UPDATE this device had already
      // started. Deliberately a separate loop over the same slots rather than
      // more branches inside the one above: an update is layered ON TOP of a
      // slot that already has a usable artifact, so it can only be resolved
      // once that base state exists, and the pass above is what produces it.
      for (const entry of LOCAL_MODEL_CATALOG) {
        if (!isPinned(entry)) continue;
        for (const preferred of candidateSlots(entry, deviceSocValue)) {
          const key = slotKey(entry.id, preferred.soc);
          const updateId = readActiveUpdateId(entry.id, preferred.soc);
          if (updateId === null) continue;

          const base = nextStates[key];
          if (base?.status !== "update-available") {
            // Either the slot no longer has a usable artifact at all (nothing
            // to update), or it is already `ready` — the update is moot. The
            // latter is a real case: the catalog can be re-pinned BACK, or a
            // previous run promoted the file and died before clearing the
            // mapping. Reclaim the staged file's space and drop the mapping.
            // `discardStagedUpdate` can only ever delete the STAGING path, so
            // this cannot touch a promoted artifact — see its doc comment.
            clearActiveUpdateId(entry.id, preferred.soc);
            void discardStagedUpdate(updateId);
            continue;
          }

          const row = downloads.find((d) => d.downloadId === updateId);
          if (!row) {
            clearActiveUpdateId(entry.id, preferred.soc);
          } else if (row.status !== "complete" && row.status !== "failed") {
            // Any non-terminal status re-attaches — NOT just "running"/"paused".
            // After a kill the UIDT engine reconstructs a persisted in-flight
            // download with phase NOT_ATTEMPTED, which classifies as "queued"
            // (staged updates run Wi-Fi-only), so a running||paused-only check
            // here would leave the update un-re-attached: no progress, no
            // auto-promote, and the stranded activeUpdate mapping would let a
            // second click start a duplicate download to the same staging path.
            // Mirrors the fresh-download boot pass above.
            nextStates[key] = {
              status: "updating",
              downloadId: base.downloadId,
              absolutePath: base.absolutePath,
              updateDownloadId: row.downloadId,
              bytesDownloaded: row.bytesDownloaded,
              totalBytes: row.totalBytes,
            };
            watchDownload(row.downloadId, (event) => {
              if (cancelled) return;
              handleUpdateDownloadEvent(entry, preferred, base, event);
            }).catch(() => {
              // Best-effort re-attach, same as the fresh-download path above.
            });
          } else if (row.status === "failed") {
            clearActiveUpdateId(entry.id, preferred.soc);
            void discardStagedUpdate(row.downloadId);
            nextStates[key] = { ...base, notice: "Update download failed. The model you have is unchanged and still usable." };
          } else if (row.status === "complete" && row.absolutePath) {
            // Downloaded but never verified/promoted — the app was killed in
            // that window. Pick it up rather than re-downloading gigabytes.
            nextStates[key] = {
              status: "promoting",
              downloadId: base.downloadId,
              absolutePath: base.absolutePath,
              updateDownloadId: row.downloadId,
            };
            void verifyAndPromoteStagedUpdate(entry, preferred, base, row.downloadId, row.absolutePath);
          }
        }
      }

      if (!cancelled && Object.keys(nextStates).length > 0) {
        setEntryStates((prev) => ({ ...prev, ...nextStates }));
      }

      // Startup orphan sweep (spec §5): remove any COMPLETED download whose
      // (id, soc) no longer corresponds to anything LOCAL_MODEL_CATALOG can
      // select — a model removed from the catalog entirely, a specific
      // hardware variant de-pinned/removed, or a pre-migration fixed-path
      // download. Best-effort and non-blocking: a failed removal is logged
      // and simply retried on the next mount (the row stays classified as
      // orphaned), never blocks rendering the rest of the model list.
      //
      // Guards `cancelled` like every other await-point in this function
      // (fix round 2, whole-branch review finding #8) — a StrictMode
      // double-mounted effect (or a real unmount) resolving after this run
      // was torn down must not go on to remove downloads / touch
      // `localStorage` on behalf of a superseded/gone component instance.
      if (cancelled) return;
      if (root) {
        const orphans = findOrphanedDownloads(downloads, root, LOCAL_MODEL_CATALOG);
        for (const orphan of orphans) {
          if (cancelled) return;
          try {
            await removeDownload(orphan.downloadId);
          } catch (err) {
            console.warn("[pidroid] orphan-sweep: failed to remove download", orphan.downloadId, err);
            continue;
          }
          if (cancelled) return;
          if (orphan.id && orphan.soc) {
            clearOnDiskRecord(orphan.id, orphan.soc);
            clearActiveDownloadId(orphan.id, orphan.soc);
            clearActiveUpdateId(orphan.id, orphan.soc);
          }
        }
      }
      if (cancelled) return;
      sweepStaleLocalStorageSlots();

      try {
        const st = await getLocalLlmStatus();
        if (!cancelled) setLlmStatus(st);
      } catch {
        // Badge just won't show — see doc comment: local-llm|status is real
        // on desktop too, so this should only fail on a genuine Android error.
      }
    }

    void boot();

    if (showHfTokenRow) {
      getCredential(HF_CREDENTIAL_PROVIDER)
        .then((token) => {
          if (cancelled) return;
          if (token) {
            setHfToken(token);
            setHfTokenSaved(true);
          }
        })
        .catch(() => {
          // Vault unavailable — treat as "no token saved".
        });
    }

    return () => {
      cancelled = true;
    };
    // Intentionally runs once on mount only: `showHfTokenRow` is derived from
    // the static catalog (never changes at runtime), the plugin functions
    // are stable module-level imports, and `client` is a stable prop
    // (constructed once in App.tsx and passed down) — nothing meaningful to
    // re-run this effect on.
  }, [client]);

  // Report the ready set to the parent on every change — see
  // `onReadyModelIdsChange`'s doc comment on the props interface above. Runs
  // after every `entryStates` update (download completes/fails, delete,
  // corrupt-detect, boot-time reattach), not just on mount, so the Active
  // Model picker's disabled state tracks a download finishing live rather
  // than only reflecting whatever was ready when Settings first opened.
  //
  // `entryStates` is keyed by SLOT (`slotKey(entry.id, soc)`), not bare
  // catalog id, since a device can now have two independent slots per entry
  // — so this can't just filter+map `entryStates`'s own keys the way a
  // single-slot design could. Instead, for each pinned catalog entry, ask
  // whether ANY of its candidate slots (`candidateSlots`) is "ready": the
  // picker's job is "would picking this model work at all", and a user who
  // downloaded the portable build should be able to pick the model even if
  // they separately have hardware acceleration toggled on with that variant
  // not yet fetched — the existing toggle-triggered auto-download (see
  // `handlePreferHardwareToggle`) is what reconciles the CURRENTLY PREFERRED
  // slot in that case, not this readiness signal.
  useEffect(() => {
    if (!onReadyModelIdsChange) return;
    const ready = new Set<string>();
    for (const entry of LOCAL_MODEL_CATALOG) {
      if (!isPinned(entry)) continue;
      // `isSlotUsable`, NOT `status === "ready"`: a slot with an update
      // available (or one being updated right now) still has a verified,
      // loadable artifact on disk, and reporting it as not-ready would grey it
      // out of the Active Model picker — breaking a model that works, which is
      // precisely what the update flow exists to avoid.
      const anySlotReady = candidateSlots(entry, deviceSoc).some((slot) =>
        isSlotUsable(entryStates[slotKey(entry.id, slot.soc)]),
      );
      if (anySlotReady) ready.add(entry.id);
    }
    onReadyModelIdsChange(ready);
  }, [entryStates, deviceSoc, onReadyModelIdsChange]);

  /** Each slot's own Download button (and the hardware-preference toggle's
   * "this slot has never been downloaded" branch): starts a FRESH download for
   * `preferred` to the FIXED destination `modelRelativePath(entry,
   * preferred.soc)`.
   *
   * Only ever used when the slot has NOTHING usable on disk. Replacing a live
   * artifact is `startSlotUpdate` below — it targets a staging path instead, so
   * it can verify before swapping. That is also why there is no
   * `previousReadyState` parameter (fix round 1, Task 7 review) any more: it
   * existed to revert a synchronous `startDownload` rejection back to the ready
   * state being replaced, and no caller of this function has one — see
   * `handleDownloadEvent`'s doc comment.
   *
   * A metered (cellular) override for a stuck download is no longer this
   * function's concern: the UIDT engine owns that now, via the plugin's
   * `forceResume` command driven from `handleForceResume`. A fresh download
   * still starts Wi-Fi/unmetered-only. */
  async function startEntryDownload(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, downloadState: "running", bytesDownloaded: 0, totalBytes: preferred.sizeBytes },
    }));
    try {
      const headers = entry.requiresHfToken && hfToken ? { Authorization: `Bearer ${hfToken}` } : undefined;
      const { downloadId } = await startDownload(
        {
          url: preferred.url,
          relativePath: modelRelativePath(entry, preferred.soc),
          headers,
          title: entry.name,
          description: "Downloading model…",
        },
        (event) => handleDownloadEvent(entry, preferred, event),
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
      setEntryStates((prev) => ({ ...prev, [key]: { status: "idle", notice: message } }));
    }
  }

  // ── Stale-artifact update flow ────────────────────────────────────────────
  // Entered only from the user clicking "Update" on an `update-available`
  // slot, or from `boot()` re-attaching one this device had already started.
  // Never auto-started: initial downloads in this app are user-initiated and
  // the reason is bandwidth and offline tolerance, so quietly pulling 5.9 GB
  // because a catalog pin moved would betray exactly that.

  /**
   * Starts the replacement download for an `update-available` (or, from the
   * boot reconciler, `ready`) slot.
   *
   * Targets `stagedUpdateRelativePath` — a sibling of the artifact, NOT the
   * artifact itself. The plugin's own TEMP_SUFFIX scheme already protects the
   * destination for the duration of the transfer, but it swaps as soon as
   * DownloadManager reports success, which is BEFORE anything has hashed the
   * result: a 200-with-wrong-bytes would replace a good model and then get
   * deleted as corrupt, leaving the device with nothing. Staging moves the swap
   * to after verification (`verifyAndPromoteStagedUpdate`).
   *
   * `current` is threaded through every failure path so a synchronous start
   * failure, a DownloadManager "failed", a hash mismatch or a failed promotion
   * all revert to the state the slot was actually still in — the old file is
   * genuinely untouched in every one of those cases.
   *
   * Two copies exist transiently, which a device short on space (the 9B is
   * 5.9 GB) may not be able to hold. That is not special-cased: DownloadManager
   * reports its own ERROR_INSUFFICIENT_SPACE, which lands in the "failed"
   * branch like any other failure and leaves the old artifact in place — a
   * graceful failure rather than a pre-flight guess about free space we cannot
   * make accurately anyway.
   */
  async function startSlotUpdate(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    current: UpdatableSlotState,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    setEntryStates((prev) => ({
      ...prev,
      [key]: {
        status: "updating",
        downloadId: current.downloadId,
        absolutePath: current.absolutePath,
        updateDownloadId: PENDING_DOWNLOAD_ID,
        bytesDownloaded: 0,
        totalBytes: preferred.sizeBytes,
      },
    }));
    try {
      const headers = entry.requiresHfToken && hfToken ? { Authorization: `Bearer ${hfToken}` } : undefined;
      const { downloadId } = await startDownload(
        {
          url: preferred.url,
          relativePath: stagedUpdateRelativePath(entry, preferred.soc),
          headers,
          allowMetered: false,
          title: entry.name,
          description: "Downloading model update…",
        },
        (event) => handleUpdateDownloadEvent(entry, preferred, current, event),
      );
      writeActiveUpdateId(entry.id, preferred.soc, downloadId);
      setEntryStates((prev) => {
        const cur = prev[key];
        if (cur && cur.status === "updating" && cur.updateDownloadId === PENDING_DOWNLOAD_ID) {
          return { ...prev, [key]: { ...cur, updateDownloadId: downloadId } };
        }
        return prev;
      });
    } catch (err) {
      const message = `Failed to start update: ${err instanceof Error ? err.message : String(err)}`;
      setEntryStates((prev) => ({ ...prev, [key]: { ...current, notice: message } }));
    }
  }

  /** `handleDownloadEvent`'s counterpart for a STAGED update download. Every
   * terminal outcome other than "downloaded successfully" reverts to `current`
   * — the still-live artifact — rather than to "idle". */
  function handleUpdateDownloadEvent(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    current: UpdatableSlotState,
    event: DownloadEvent,
  ): void {
    const key = slotKey(entry.id, preferred.soc);
    // Every non-terminal status keeps the slot "updating" — not just
    // "running"/"paused". The UIDT download engine also emits "queued",
    // "retrying", "blocked_metered" and "blocked_no_network"; treating those
    // as terminal (the original code silently dropped them) would freeze the
    // update's progress and, worse, strand it on boot re-attach — see the
    // matching non-terminal check in the boot pass and in handleDownloadEvent.
    if (event.status !== "complete" && event.status !== "failed") {
      setEntryStates((prev) => ({
        ...prev,
        [key]: {
          status: "updating",
          downloadId: current.downloadId,
          absolutePath: current.absolutePath,
          updateDownloadId: event.downloadId,
          bytesDownloaded: event.bytesDownloaded,
          totalBytes: event.totalBytes,
        },
      }));
    } else if (event.status === "complete") {
      // Deliberately does NOT clear the activeUpdate mapping here — the
      // download is done but nothing has been verified or promoted yet, and
      // that mapping is what lets a boot after a kill in this window resume
      // instead of stranding the staged file. See `activeUpdateStorageKey`.
      if (!event.absolutePath) {
        clearActiveUpdateId(entry.id, preferred.soc);
        setEntryStates((prev) => ({ ...prev, [key]: { ...current, notice: "Update completed without a file path" } }));
        return;
      }
      setEntryStates((prev) => ({
        ...prev,
        [key]: {
          status: "promoting",
          downloadId: current.downloadId,
          absolutePath: current.absolutePath,
          updateDownloadId: event.downloadId,
        },
      }));
      void verifyAndPromoteStagedUpdate(entry, preferred, current, event.downloadId, event.absolutePath);
    } else if (event.status === "failed") {
      clearActiveUpdateId(entry.id, preferred.soc);
      void discardStagedUpdate(event.downloadId);
      const notice = event.reason
        ? `Update download failed: ${event.reason}. The model you have is unchanged and still usable.`
        : "Update download failed. The model you have is unchanged and still usable.";
      setEntryStates((prev) => ({ ...prev, [key]: { ...current, notice } }));
    }
  }

  /**
   * Removes a staged update's download row and, with it, the staging file.
   *
   * Safe against the artifact in use, and the reason is worth stating because
   * it is not obvious: `DownloaderPlugin.kt`'s `removeById` deletes the row's
   * own temp file and — only for an already-moved SUCCESSFUL row — the path
   * that temp file was named after. For a staged update that path is the
   * STAGING path (`…/model.gguf` + STAGED_UPDATE_SUFFIX), never the artifact
   * path, because the staging suffix sits between the artifact name and the
   * plugin's own TEMP_SUFFIX. So this can only ever reclaim the replacement,
   * never the file it was going to replace.
   *
   * Best-effort: a failure just leaves a staging file behind, which the orphan
   * sweep deliberately will not reap (see `orphan-sweep.ts`) and a later update
   * attempt overwrites anyway.
   */
  async function discardStagedUpdate(updateDownloadId: number): Promise<void> {
    if (updateDownloadId === PENDING_DOWNLOAD_ID) return;
    try {
      await removeDownload(updateDownloadId);
    } catch (err) {
      console.warn("[pidroid] failed to discard staged update download", updateDownloadId, err);
    }
  }

  /**
   * Hashes the staged file and, only on a match, atomically promotes it over
   * the artifact — the verify-before-swap step the whole flow exists for.
   *
   * The hash is compared against `preferred.sha256`, read at THIS moment rather
   * than captured when the update started. That is what makes a second re-pin
   * landing mid-update safe: an app update that re-pins the entry again while a
   * download is in flight leaves the staged bytes matching neither the file on
   * disk nor the catalog, and this comparison rejects them instead of promoting
   * an already-superseded build. The user is told to retry, and the artifact
   * they have keeps working in the meantime.
   *
   * Ordering is load-bearing: promote first, and only then write the
   * bookkeeping. Persisting "the new hash is what's on disk" before the rename
   * actually succeeded would leave a device claiming a build it does not have —
   * the re-apply-path gap this feature is otherwise fixing.
   *
   * On promotion failure the activeUpdate mapping is deliberately KEPT: the
   * staged file is verified-good and still there, so the next boot retries the
   * promotion rather than re-downloading gigabytes.
   */
  async function verifyAndPromoteStagedUpdate(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    current: UpdatableSlotState,
    updateDownloadId: number,
    stagedAbsolutePath: string,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const revertWith = (notice: string) =>
      setEntryStates((prev) => ({ ...prev, [key]: { ...current, notice } }));
    try {
      const { hex } = await sha256(stagedAbsolutePath);
      if (hex.toLowerCase() !== preferred.sha256.toLowerCase()) {
        clearActiveUpdateId(entry.id, preferred.soc);
        await discardStagedUpdate(updateDownloadId);
        revertWith(
          "Update rejected: the downloaded file did not match the catalog's sha256. " +
            "The model you have is unchanged and still usable — try again later.",
        );
        return;
      }

      const { path: promotedPath } = await promoteStagedFile(stagedAbsolutePath);
      clearActiveUpdateId(entry.id, preferred.soc);

      // ORDER IS CRASH-SAFETY, NOT STYLE (fix round 2, review). These are three
      // separate `localStorage` writes with the process free to die between any
      // two of them, and the file on disk is ALREADY the new build by this
      // point. The rule that makes every intermediate state non-destructive:
      // the record moves to the new hash FIRST, and the old build's verified
      // flag is dropped LAST.
      //
      // What the original order (clear old flag → write new flag → write
      // record) did: a kill after the clear left record = OLD with no flag
      // covering it, so the next boot's `reverifyOnDiskFile` hashed the file,
      // measured the NEW hash, found it ≠ the record's OLD one, and took the
      // corrupt branch — deleting a perfectly good, current artifact. Note the
      // literal one-line swap of the two flag calls does NOT fix that: the
      // dangerous window is "record still OLD, old flag already gone", which
      // survives any reordering that leaves `writeOnDiskRecord` last.
      //
      // Each window under this order:
      //  - killed before the record write: record OLD, old flag still present
      //    and still pointing at the artifact path, so boot takes
      //    `resolveCompletedState`'s no-rehash branch and reports
      //    `update-available`. Wrong but harmless — the file is intact and the
      //    offered update is merely redundant. This window cannot be closed by
      //    ordering at all (it spans a filesystem op and a localStorage write);
      //    it is the reason the corrupt branch also carries the
      //    matches-the-catalog escape hatch in `reverifyOnDiskFile`.
      //  - killed between record and new flag: record NEW, no flag. Boot
      //    re-hashes once, matches, writes the flag, reports `ready`. Correct,
      //    costs one hash of a multi-GB file.
      //  - killed between new flag and clearing the old: a stale `verified:<old>`
      //    key survives. Harmless by construction — nothing ever looks it up
      //    again, and `sweepStaleLocalStorageSlots`'s doc comment already says
      //    exactly that about `verified:*` keys.
      //
      // So this is genuinely crash-safe against data loss, not merely tidier.
      // A single write COULD carry both facts — see the note in
      // `verifiedStorageKey`/`OnDiskRecord` territory: folding the verified
      // path into the on-disk record (`{downloadedSha256, verifiedAbsolutePath}`)
      // makes it one `setItem`, which is atomic per key, and deletes this
      // ordering hazard rather than sequencing around it. That is a persisted
      // shape change needing a migration for records already on devices, so it
      // is deliberately not bundled into a fix round.
      const previousRecord = readOnDiskRecord(entry.id, preferred.soc);
      writeOnDiskRecord(entry.id, preferred.soc, { downloadedSha256: preferred.sha256 });
      writeVerifiedFlag(entry.id, preferred.sha256, promotedPath);
      if (previousRecord) clearVerifiedFlag(entry.id, previousRecord.downloadedSha256);

      try {
        // The worker's `local-model-provider.ts` tracks "which model is loaded"
        // as a scalar and has no way to observe a plain filesystem swap, so
        // without this it would keep serving the OLD content from an already-
        // open handle. Fired only now, once the swap is CONFIRMED good — never
        // eagerly at the start of the update, which would interrupt generation
        // with the perfectly valid old model for the whole download window.
        await unloadModel();
      } catch {
        // Best-effort — see local-model-provider.ts's `ensureModelLoaded` doc
        // comment for the residual staleness risk if this native call itself
        // fails silently. The swap already succeeded, so the slot still goes
        // ready.
      }
      // The staged row's file is gone (we just renamed it away), so this only
      // drops DownloadManager's bookkeeping. The artifact path stays owned by
      // `current.downloadId` — the row Delete must use to actually remove it.
      await discardStagedUpdate(updateDownloadId);

      setEntryStates((prev) => ({
        ...prev,
        [key]: { status: "ready", downloadId: current.downloadId, absolutePath: promotedPath },
      }));
    } catch (err) {
      revertWith(
        `Update failed: ${err instanceof Error ? err.message : String(err)}. ` +
          "The model you have is unchanged and still usable.",
      );
    }
  }

  /** Cancels an in-flight update, reverting to the artifact that never stopped
   * being usable. A failed native cancel is surfaced rather than assumed
   * successful — same handling, and same reasoning, as `handleCancel`. */
  async function handleCancelUpdate(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (!current || current.status !== "updating" || current.updateDownloadId === PENDING_DOWNLOAD_ID) return;
    try {
      await cancelDownload(current.updateDownloadId);
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Cancel failed: ${err instanceof Error ? err.message : String(err)}` },
      }));
      return;
    }
    clearActiveUpdateId(entry.id, preferred.soc);
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "update-available", downloadId: current.downloadId, absolutePath: current.absolutePath },
    }));
  }

  /**
   * Toggle handler: persists the setting via Pi RPC (never `localStorage`
   * for the setting itself), then recomputes `selectArtifact` for every
   * pinned entry and, for the newly-preferred slot, either starts a FRESH
   * download (never downloaded this exact slot before, but the ENTRY has
   * some OTHER slot already downloaded — `classifyOnDiskArtifact` says
   * `"absent"` for the target slot only) or does nothing (already downloaded
   * for this exact slot — instant switch).
   *
   * The `"stale"` case deliberately does NOTHING here, and that is a change:
   * this used to auto-`redownloadEntry` a slot whose on-disk hash no longer
   * matched the catalog's. With per-slot `(id, soc)` keying, that condition no
   * longer means "wrong variant" (the key already separates variants) — it
   * means "the catalog was re-pinned", i.e. exactly the staleness this
   * feature surfaces. Auto-downloading it would be both an unrequested
   * multi-gigabyte transfer and an UNSTAGED replacement. Such a slot is
   * already in `update-available` from the boot classification, with an
   * Update button; the user decides.
   *
   * Fix round 2 (whole-branch review, finding #1): the `"absent"` branch is
   * load-bearing — an earlier version keyed only off the stale check, which is
   * `false` when nothing is downloaded, so toggling ON to a slot that had never
   * been downloaded at all silently did nothing and the worker's
   * `ensureModelLoaded` would then try to `load_model` a nonexistent file on
   * the next chat turn.
   *
   * `entryHasAnyOnDiskRecord` below guards a case the finding's own
   * suggested fix (and hand-trace) did NOT actually cover: this loop runs
   * over EVERY pinned catalog entry on EVERY toggle, not just the one(s)
   * the user has touched. Without this guard, a bare
   * `onDiskRecord === null -> startEntryDownload` would auto-start a fresh
   * (potentially multi-gigabyte) download for every OTHER pinned entry the
   * user has never downloaded at all, the instant they toggle the
   * preference for an unrelated model — reproduced while writing this fix's
   * E2E coverage (`local-model-variant-journey.spec.ts`'s
   * "switching back..." test started seeing 3 unexpected extra
   * `start_download` calls, one per untouched pinned entry in the real
   * catalog). The branch below only auto-downloads a slot when the ENTRY
   * already has at least one OTHER slot downloaded — i.e. the user has
   * already engaged with this specific model — matching the finding's own
   * verification hand-trace: "entry never downloaded at all (both records
   * null) -> toggle does nothing for it".
   */
  async function handlePreferHardwareToggle(next: boolean): Promise<void> {
    setPreferHardwareBusy(true);
    setHwToggleStatus("");
    try {
      await client?.setPreferHardwareAcceleratedModels(next);
    } catch (err) {
      setPreferHardwareBusy(false);
      setHwToggleStatus(`Failed to save: ${err instanceof Error ? err.message : String(err)}`);
      return; // preferHardware state untouched — checkbox reverts to its prior value
    }
    setPreferHardware(next);

    for (const entry of LOCAL_MODEL_CATALOG) {
      if (!isPinned(entry)) continue;
      const preferred = selectArtifact(entry, deviceSoc, next);
      if (!preferred) continue;
      const entryHasAnyOnDiskRecord = candidateSlots(entry, deviceSoc).some(
        (slot) => readOnDiskRecord(entry.id, slot.soc) !== null,
      );
      if (!entryHasAnyOnDiskRecord) continue; // never downloaded ANY slot of this entry — nothing to reconcile
      if (classifyOnDiskArtifact(readOnDiskRecord(entry.id, preferred.soc), preferred) === "absent") {
        // Never downloaded this exact slot before, but the entry's OTHER slot
        // is already downloaded (checked above) — fresh download.
        await startEntryDownload(entry, preferred);
      }
      // "current": already downloaded+verified for this exact slot — instant
      // switch, nothing to do.
      // "stale":  already surfaced as `update-available` with its own Update
      //           button — never auto-downloaded here, see the doc comment.
    }

    setPreferHardwareBusy(false);
  }

  async function handleCancel(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (!current || current.status !== "downloading" || current.downloadId === PENDING_DOWNLOAD_ID) return;
    try {
      await cancelDownload(current.downloadId);
    } catch (err) {
      // Fix round 1 (IMPORTANT): a failed native cancel must NOT be
      // silently treated as success — the download is presumably still
      // running. Stay in "downloading" (keep the mapping so a remount can
      // still reattach) and surface the failure so the user can retry the
      // cancel, consistent with every other fallible call path here.
      setEntryStates((prev) => ({ ...prev, [key]: { ...current, notice: `Cancel failed: ${err instanceof Error ? err.message : String(err)}` } }));
      return;
    }
    clearActiveDownloadId(entry.id, preferred.soc);
    setEntryStates((prev) => ({ ...prev, [key]: IDLE_STATE }));
  }

  /** Forces a stuck download to resume right now — used for BOTH
   * `blocked_metered` (needs cellular permission) and `retrying` (just
   * skip the engine's own backoff wait); the plugin's `forceResume`
   * command decides internally which one applies, this component doesn't
   * need to know. This is a TRUE resume (Range-based, via the UIDT engine)
   * — no bytes are lost, so there is no data-loss warning here (contrast
   * `handleForceRestart` below, which explicitly discards progress). A
   * failure keeps the row in its current "downloading" state with a
   * notice, same posture as `handleCancel`, rather than silently dropping
   * to idle. */
  async function handleForceResume(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (
      !current ||
      current.status !== "downloading" ||
      (current.downloadState !== "blocked_metered" && current.downloadState !== "retrying") ||
      current.downloadId === PENDING_DOWNLOAD_ID
    ) {
      return;
    }
    // Optimistically clear the blocked/retrying state right away — mirrors
    // startEntryDownload's PENDING_DOWNLOAD_ID placeholder for its own
    // async gap. Without this, entryStates keeps showing the OLD downloadId
    // and downloadState (button still visible, still clickable) until the
    // first event from the NEW download's channel arrives: a Cancel click
    // in that window targets a downloadId the plugin already removed
    // (no-op) and then wipes the mapping to the real live download, and a
    // rapid second click re-fires forceResume against the same stale
    // (already-dropped) downloadId, which the plugin correctly rejects but
    // surfaces as a confusing error even though the first call succeeded.
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, downloadState: "running", bytesDownloaded: current.bytesDownloaded, totalBytes: current.totalBytes },
    }));
    try {
      const { downloadId } = await forceResume(current.downloadId, (event) => handleDownloadEvent(entry, preferred, event));
      writeActiveDownloadId(entry.id, preferred.soc, downloadId);
      setEntryStates((prev) => {
        const cur = prev[key];
        if (cur && cur.status === "downloading" && cur.downloadId === PENDING_DOWNLOAD_ID) {
          return { ...prev, [key]: { ...cur, downloadId } };
        }
        return prev;
      });
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Couldn't restart the download: ${err instanceof Error ? err.message : String(err)}` },
      }));
    }
  }

  /** Discards any bytes already downloaded and restarts from byte 0 — the
   * explicit escape hatch for a resume that's stuck or a partial file
   * that's corrupted (original requirement: allow forcing a retry-skip
   * even at the cost of losing progress, with a warning). Distinct from
   * `handleForceResume`, which never loses data. Same optimistic-update
   * pattern as `handleForceResume` — see that function's comment for why. */
  async function handleForceRestart(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (
      !current ||
      current.status !== "downloading" ||
      (current.downloadState !== "blocked_metered" && current.downloadState !== "retrying") ||
      current.downloadId === PENDING_DOWNLOAD_ID
    ) {
      return;
    }
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, downloadState: "running", bytesDownloaded: 0, totalBytes: current.totalBytes },
    }));
    try {
      const { downloadId } = await forceRestart(current.downloadId, (event) => handleDownloadEvent(entry, preferred, event));
      writeActiveDownloadId(entry.id, preferred.soc, downloadId);
      setEntryStates((prev) => {
        const cur = prev[key];
        if (cur && cur.status === "downloading" && cur.downloadId === PENDING_DOWNLOAD_ID) {
          return { ...prev, [key]: { ...cur, downloadId } };
        }
        return prev;
      });
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Couldn't restart the download: ${err instanceof Error ? err.message : String(err)}` },
      }));
    }
  }

  /** Pauses an actively running/queued download — mirrors `handleCancel`'s
   * shape (no Channel needed; `pauseDownload` resolves `void`, unlike
   * `forceResume`/`forceRestart`/the new `handleResume`). Deliberately does
   * NOT set `downloadState` to `"paused"` itself: unlike `handleResume`/
   * `handleForceResume`/`handleForceRestart`, which DO hardcode an
   * optimistic `downloadState: "running"` placeholder (always paired with
   * `PENDING_DOWNLOAD_ID`) to bridge the gap until a new downloadId comes
   * back, `pauseDownload` hands back no new id for this handler to bridge
   * toward — there is nothing to optimistically swap to. So `"paused"`
   * specifically is always sourced from the real event: the plugin emits
   * it on the download's already-registered onEvent channel (from whenever
   * it started being watched), and `handleDownloadEvent` picks it up the
   * same way it picks up every other status.
   *
   * Scoped to `"running"`/`"queued"` only (UX judgment call — see the task
   * report): `blocked_metered` and `retrying` already show their own action
   * buttons (force-cellular/retry-now, plus start-over once bytes exist), so
   * a Pause button there would pile a fourth button onto an already-busy
   * row without adding anything a user actually needs — those states are
   * already "not currently transferring", which is what Pause is for. */
  async function handlePause(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (
      !current ||
      current.status !== "downloading" ||
      (current.downloadState !== "running" && current.downloadState !== "queued") ||
      current.downloadId === PENDING_DOWNLOAD_ID
    ) {
      return;
    }
    try {
      await pauseDownload(current.downloadId);
    } catch (err) {
      // Same posture as handleCancel/handleForceResume on failure: stay put
      // and surface the error, rather than guessing at a new state — the
      // real "paused" (or lack thereof) event is still the source of truth.
      //
      // Whole-branch review finding: only apply that notice if NOTHING else
      // moved this slot on during the await. Unlike handleCancel/
      // handleForceResume/handleForceRestart, this handler sets no
      // optimistic placeholder to block concurrent transitions (see this
      // function's own doc comment for why it can't) — so a real
      // DownloadEvent (the download completing while the pause call is
      // still in flight) or another user action (Cancel) can legitimately
      // advance entryStates[key] past `current` before this catch runs.
      // Blindly restoring `current` would clobber that newer state (e.g. a
      // "ready" row) with a stale "downloading" row and a "Pause failed"
      // notice. `prev[key] === current` detects "still exactly the object I
      // captured before the await" — entryStates values are always replaced
      // wholesale, never mutated in place, so referential equality is a
      // precise freshness check here.
      setEntryStates((prev) =>
        prev[key] === current
          ? { ...prev, [key]: { ...current, notice: `Pause failed: ${err instanceof Error ? err.message : String(err)}` } }
          : prev,
      );
    }
  }

  /** Resumes a paused download — same optimistic-update shape as
   * `handleForceResume` (needs a Channel: `unpauseDownload` re-enters "live"
   * state and keeps emitting progress events to the caller). Unlike
   * `handleForceRestart`, this preserves `bytesDownloaded` rather than
   * resetting to 0 — pausing never discards bytes (same primitive as the
   * automatic Wi-Fi-loss pause, per the plan's Design section), so resuming
   * shouldn't lose them either. */
  async function handleResume(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (
      !current ||
      current.status !== "downloading" ||
      current.downloadState !== "paused" ||
      current.downloadId === PENDING_DOWNLOAD_ID
    ) {
      return;
    }
    // Optimistically clear the paused state right away — mirrors
    // handleForceResume's placeholder handling of its own async gap (see
    // that function's comment for the race it avoids).
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, downloadState: "running", bytesDownloaded: current.bytesDownloaded, totalBytes: current.totalBytes },
    }));
    try {
      const { downloadId } = await unpauseDownload(current.downloadId, (event) => handleDownloadEvent(entry, preferred, event));
      writeActiveDownloadId(entry.id, preferred.soc, downloadId);
      setEntryStates((prev) => {
        const cur = prev[key];
        if (cur && cur.status === "downloading" && cur.downloadId === PENDING_DOWNLOAD_ID) {
          return { ...prev, [key]: { ...cur, downloadId } };
        }
        return prev;
      });
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Couldn't resume the download: ${err instanceof Error ? err.message : String(err)}` },
      }));
    }
  }

  /** Explicit user deletion — the ONE path that removes a usable artifact.
   * Accepts `update-available` as well as `ready`: an entry with an update
   * pending is still an entry the user is allowed to reclaim the space from,
   * and refusing would be a strange consequence of a catalog re-pin. Not
   * offered while an update is in flight (`updating`/`promoting`) — Cancel is
   * the control for that, and deleting the artifact out from under a promotion
   * about to rename over it would be a race for no benefit. On failure the
   * slot is restored to exactly the status it had, not flattened to "ready". */
  async function handleDelete(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (!current || (current.status !== "ready" && current.status !== "update-available")) return;
    try {
      await removeDownload(current.downloadId);
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Delete failed: ${err instanceof Error ? err.message : String(err)}` },
      }));
      return;
    }
    const onDiskRecord = readOnDiskRecord(entry.id, preferred.soc);
    if (onDiskRecord) clearVerifiedFlag(entry.id, onDiskRecord.downloadedSha256);
    clearOnDiskRecord(entry.id, preferred.soc);
    // Defensive — the mapping should already be gone by the time an entry
    // reaches "ready" (cleared on the "complete" event/row), but clear it
    // unconditionally so a stale mapping can never resurrect a deleted
    // download on a future mount.
    clearActiveDownloadId(entry.id, preferred.soc);
    setEntryStates((prev) => ({ ...prev, [key]: IDLE_STATE }));
  }

  async function handleSaveHfToken(): Promise<void> {
    const trimmed = hfTokenInput.trim();
    if (!trimmed) return;
    setHfTokenStatus("Saving…");
    try {
      await setCredential(HF_CREDENTIAL_PROVIDER, trimmed);
      setHfToken(trimmed);
      setHfTokenSaved(true);
      setHfTokenInput("");
      setHfTokenStatus("Saved.");
    } catch (err) {
      setHfTokenStatus(`Failed to save: ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  async function handleClearHfToken(): Promise<void> {
    setHfTokenStatus("Clearing…");
    try {
      await removeCredential(HF_CREDENTIAL_PROVIDER);
      setHfToken(null);
      setHfTokenSaved(false);
      setHfTokenStatus("Cleared.");
    } catch (err) {
      setHfTokenStatus(`Failed to clear: ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  if (platformSupported === null) {
    return <p className="settings-hint">Checking local model support…</p>;
  }

  if (platformSupported === false) {
    return (
      <p className="settings-hint" data-testid="local-model-platform-unsupported">
        On-device models require Android.
        {platformError ? ` (${platformError})` : ""}
      </p>
    );
  }

  return (
    <>
      <div className="settings-row">
        <label htmlFor="local-model-prefer-hw">Use hardware-optimized model builds</label>
        <input
          id="local-model-prefer-hw"
          type="checkbox"
          data-testid="prefer-hw-models"
          checked={preferHardware}
          disabled={preferHardwareBusy}
          onChange={(e) => void handlePreferHardwareToggle(e.target.checked)}
        />
        <span className="settings-hint">
          Download and run a SoC-optimized build for this device when one is available, instead of the portable build.
        </span>
      </div>
      {hwToggleStatus && (
        <p className="settings-hint" data-testid="prefer-hw-models-notice">
          {hwToggleStatus}
        </p>
      )}

      <div className="settings-row">
        <label htmlFor="local-model-constrained-decoding">Constrained decoding</label>
        <select
          id="local-model-constrained-decoding"
          data-testid="local-model-constrained-decoding"
          value={constrainedDecoding}
          onChange={(e) => handleConstrainedDecodingChange(e.target.value as ConstrainedDecodingMode)}
        >
          {/* Labels state what each engine actually does with this value. The
              two engines genuinely differ, and the old single label
              ("Auto (on when tools are available)") described neither
              correctly: LiteRT-LM's tools-present heuristic lives in
              `LiteRtLmEngineHost.kt`'s `constrainedDecodingFor` (on iff the
              turn declares tools), while llama.cpp has NO tools condition at
              all and, since the abort gate, resolves auto to OFF (see
              `constrained_decoding_enabled_for` in the plugin's
              llama/generate.rs). */}
          <option value="auto">Auto — LiteRT-LM: when tools are used; llama.cpp: off</option>
          <option value="on">Always on — can terminate the app on llama.cpp</option>
          <option value="off">Off</option>
        </select>
      </div>
      <span className="settings-hint">
        Constrains the on-device model's output to the tool-call grammar its own chat template
        declares. On LiteRT-LM, Auto engages it only for turns that declare tools. On llama.cpp,
        Auto leaves it off entirely and there is no tools condition at all: arming llama.cpp's
        grammar sampler puts a <code>GGML_ASSERT</code> on the decode path, and that calls{" "}
        <code>abort()</code>.
      </span>
      {constrainedDecoding === "on" && LLAMA_CPP_REACHABLE && (
        <p className="settings-hint" data-testid="local-model-constrained-decoding-warning">
          <strong>Always on arms llama.cpp's grammar sampler for this catalog's GGUF models.</strong>{" "}
          If a grammar rejects what the model wrote, llama.cpp calls <code>abort()</code> and the
          whole app process is killed — not the turn. There is no error message and no crash dialog,
          and the current reply is lost. This path has never been exercised on a real device. Leave
          this on Auto unless you are deliberately testing it.
        </p>
      )}

      <div className="settings-row">
        <label htmlFor="local-model-speculative-decoding">Speculative decoding (MTP)</label>
        <select
          id="local-model-speculative-decoding"
          data-testid="local-model-speculative-decoding"
          value={speculativeDecoding}
          onChange={(e) => handleSpeculativeDecodingChange(e.target.value as SpeculativeDecodingMode)}
        >
          <option value="auto">Auto (use the model's default)</option>
          <option value="on">Always on</option>
          <option value="off">Always off</option>
        </select>
      </div>
      <span className="settings-hint">
        Forces multi-token prediction on or off at load time. Most community model conversions have
        no MTP head — forcing "On" for one of those will fail to load; use "Load now" below to check.
      </span>
      {showHfTokenRow && (
        <div className="settings-row">
          <label htmlFor="local-model-hf-token">Hugging Face token</label>
          <input
            id="local-model-hf-token"
            type="password"
            data-testid="local-model-hf-token-input"
            placeholder={hfTokenSaved ? "Token set — leave blank to keep" : "hf_…"}
            value={hfTokenInput}
            onChange={(e) => setHfTokenInput(e.target.value)}
          />
          <button type="button" data-testid="local-model-hf-token-save" onClick={() => void handleSaveHfToken()}>
            Save
          </button>
          {hfTokenSaved && (
            <button type="button" data-testid="local-model-hf-token-clear" onClick={() => void handleClearHfToken()}>
              Clear
            </button>
          )}
        </div>
      )}
      {showHfTokenRow && hfTokenStatus && <p className="settings-hint">{hfTokenStatus}</p>}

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
              // `isSlotUsable`, not `status === "ready"`: the badge reports
              // what the ENGINE has loaded, and the engine keeps happily
              // serving a stale artifact (that is the point) — hiding the
              // badge the moment an update appears would misreport a model
              // that is very much running.
              const isActive =
                isSlotUsable(state) && llmStatus?.loaded === true && expectedPath !== null && llmStatus?.modelPath === expectedPath;
              const isCurrentlyPreferred = slot.soc === preferredForDisplay.soc;
              const testIdSuffix = `${entry.id}-${slot.soc}`;

              return (
                <div className="settings-row" key={slot.soc} data-testid={`local-model-variant-row-${testIdSuffix}`}>
                  <label>
                    {entry.name}
                    {slots.length > 1 ? ` — ${formatSlotRowLabel(slot.soc)}` : ""}
                  </label>
                  {/* Task 9: engine runtime badge + runtime-scoped backend
                      label. Resolved per SLOT via `runtimeForSlot`/
                      `backendsForSlot` (not `entry.runtime`/`entry.backends`
                      directly) — a variant is free to declare a different
                      runtime AND backends list than its parent entry, and
                      this is exactly the slot whose artifact will actually
                      be downloaded/loaded. Fix round 1 (Task 9 review,
                      Important 1): a reviewer's mutation test proved that
                      swapping `runtimeForSlot(entry, slot.soc)` for the
                      simpler-but-wrong `entry.runtime` here left every
                      local-model E2E test green, because no fixture had a
                      variant whose runtime diverged from its parent's — see
                      catalog.ts's `llama-guard-7b-gguf` E2E fixture and
                      local-model-settings.spec.ts's "a variant's own runtime
                      overrides its parent's" test, added specifically to pin
                      this. See `runtimeForSlot`/`backendsForSlot`'s doc
                      comments in ../local-llm/catalog and
                      `formatBackendsLabel` above. */}
                  <span className="settings-hint" data-testid={`local-model-runtime-${testIdSuffix}`}>
                    {runtimeForSlot(entry, slot.soc)}
                  </span>
                  <span className="settings-hint" data-testid={`local-model-backends-${testIdSuffix}`}>
                    {formatBackendsLabel(runtimeForSlot(entry, slot.soc), backendsForSlot(entry, slot.soc))}
                  </span>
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
                      {state.downloadState === "blocked_metered" && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-wifi-wait-${testIdSuffix}`}>
                            Waiting for Wi-Fi
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-force-cellular-${testIdSuffix}`}
                            onClick={() => void handleForceResume(entry, slot)}
                          >
                            Download over cellular data anyway
                          </button>
                        </>
                      )}
                      {state.downloadState === "retrying" && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-retrying-${testIdSuffix}`}>
                            Having trouble downloading
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-retry-now-${testIdSuffix}`}
                            onClick={() => void handleForceResume(entry, slot)}
                          >
                            Retry now
                          </button>
                        </>
                      )}
                      {(state.downloadState === "blocked_metered" || state.downloadState === "retrying") && state.bytesDownloaded > 0 && (
                        <button
                          type="button"
                          data-testid={`local-model-force-restart-${testIdSuffix}`}
                          onClick={() => void handleForceRestart(entry, slot)}
                          title="Discards the partial download and starts over from the beginning"
                        >
                          Start over instead
                        </button>
                      )}
                      {state.downloadState === "blocked_no_network" && (
                        <span className="settings-hint" data-testid={`local-model-no-network-${testIdSuffix}`}>
                          No internet connection
                        </span>
                      )}
                      {(state.downloadState === "running" || state.downloadState === "queued") &&
                        state.downloadId !== PENDING_DOWNLOAD_ID && (
                          <button
                            type="button"
                            data-testid={`local-model-pause-${testIdSuffix}`}
                            onClick={() => void handlePause(entry, slot)}
                          >
                            Pause
                          </button>
                        )}
                      {state.downloadState === "paused" && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-paused-${testIdSuffix}`}>
                            Paused
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-resume-${testIdSuffix}`}
                            onClick={() => void handleResume(entry, slot)}
                          >
                            Resume
                          </button>
                        </>
                      )}
                      {state.downloadId !== PENDING_DOWNLOAD_ID && (
                        <button type="button" data-testid={`local-model-cancel-${testIdSuffix}`} onClick={() => void handleCancel(entry, slot)}>
                          Cancel
                        </button>
                      )}
                    </>
                  )}

                  {state.status === "verifying" && <span className="settings-hint">Verifying…</span>}

                  {/* The stale-artifact update controls. Rendered ALONGSIDE
                      the usable-slot controls below (Delete / Load now /
                      active badge), never instead of them — an entry with an
                      update pending is a working entry, and the row has to
                      read that way. */}
                  {state.status === "update-available" && (
                    <>
                      <button
                        type="button"
                        data-testid={`local-model-update-${testIdSuffix}`}
                        disabled={hfTokenMissing}
                        title={hfTokenMissing ? "Hugging Face token required" : undefined}
                        onClick={() => void startSlotUpdate(entry, slot, state)}
                      >
                        Update
                      </button>
                      <span className="settings-hint" data-testid={`local-model-update-hint-${testIdSuffix}`}>
                        A newer build is available ({formatBytes(slot.sizeBytes)}, requires Wi-Fi/unmetered network).
                        The build you have keeps working until the new one has downloaded and verified.
                        {hfTokenMissing ? " · Hugging Face token required" : ""}
                      </span>
                    </>
                  )}

                  {state.status === "updating" && (
                    <>
                      <progress
                        data-testid={`local-model-progress-${testIdSuffix}`}
                        value={state.bytesDownloaded}
                        max={state.totalBytes || 1}
                      />
                      <span className="settings-hint">
                        Updating — {formatBytes(state.bytesDownloaded)} / {formatBytes(state.totalBytes)}. The build you
                        have is still in use.
                      </span>
                      {state.updateDownloadId !== PENDING_DOWNLOAD_ID && (
                        <button
                          type="button"
                          data-testid={`local-model-cancel-${testIdSuffix}`}
                          onClick={() => void handleCancelUpdate(entry, slot)}
                        >
                          Cancel
                        </button>
                      )}
                    </>
                  )}

                  {state.status === "promoting" && <span className="settings-hint">Verifying update…</span>}

                  {isSlotUsable(state) && (
                    <>
                      {(state.status === "ready" || state.status === "update-available") && (
                        <button type="button" data-testid={`local-model-delete-${testIdSuffix}`} onClick={() => void handleDelete(entry, slot)}>
                          Delete
                        </button>
                      )}
                      {(slots.length === 1 || isCurrentlyPreferred) && (
                        <button
                          type="button"
                          data-testid={`local-model-load-now-${entry.id}`}
                          disabled={loadNowBusy[entry.id] === true}
                          onClick={() => void handleLoadNow(entry.id)}
                        >
                          {loadNowBusy[entry.id] === true ? "Loading…" : "Load now"}
                        </button>
                      )}
                      {isActive && llmStatus?.activeBackend && (
                        <span className="settings-hint" data-testid={`local-model-badge-${testIdSuffix}`}>
                          Active backend: {llmStatus.activeBackend}
                          {llmStatus.supportsSpeculativeDecoding !== undefined && (
                            <>
                              <br />
                              MTP: {llmStatus.supportsSpeculativeDecoding ? "supported" : "not supported"}
                            </>
                          )}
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
    </>
  );
}

export default LocalModelSection;
