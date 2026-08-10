/**
 * Pure classifier: given every `listDownloads()` row and the downloads root,
 * decides which COMPLETED rows no longer correspond to any variant slot the
 * current `LOCAL_MODEL_CATALOG` can select. See
 * docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md
 * §5. A row is orphaned when its `absolutePath` doesn't parse into
 * `models/<id>/<soc>/<artifactFileName>` (`model.litertlm` or `model.gguf`,
 * see `./catalog`'s `artifactFileName`) under the downloads root at all
 * (covers a pre-this-feature fixed-path download, which is missing the soc
 * segment entirely), OR its `id` is no longer in the catalog, OR its `soc`
 * is neither `"portable"` nor a currently-PINNED variant's soc for that
 * entry (covers a specific hardware variant being de-pinned/removed while
 * the model itself stays), OR its filename no longer matches the entry's
 * currently-declared `runtime` (covers a stale `.litertlm` left behind when
 * an entry switches to `llama-cpp`, or vice versa — that file can never be
 * selected again since `modelRelativePath` only ever resolves to the
 * runtime-derived filename). Running/paused/failed rows are never flagged —
 * only a "complete" row can be a stale leftover FILE worth reclaiming.
 *
 * ONE deliberate exception, added with the stale-artifact update flow: a
 * STAGING file (`<artifactFileName><STAGED_UPDATE_SUFFIX>`, see `./catalog`)
 * belonging to a slot that is otherwise valid is NEVER an orphan. That file is
 * the in-flight half of a verify-before-swap update, and reaping it would
 * cancel a running (multi-gigabyte) update the user explicitly started — the
 * exact "never leave the user worse off" rule the feature is built around. Its
 * lifecycle is owned by `LocalModelSection.tsx` instead, which removes it on
 * every terminal outcome it can observe (hash mismatch, failed/cancelled
 * download, a boot that finds a staged row for a slot that no longer needs
 * updating). A staging file whose slot is INVALID (unknown id/soc, or a
 * runtime whose artifact filename no longer matches) is still an orphan — no
 * update flow can ever adopt it.
 */
import {
  artifactFileName,
  isVariantPinned,
  modelRelativePath,
  runtimeForSlot,
  STAGED_UPDATE_SUFFIX,
  type LocalModelEntry,
} from "./catalog";
import { selectArtifact, type DeviceSoc } from "./select-variant";
import type { DownloadEntry } from "@pidroid/plugin-file-downloader";

export interface OrphanedSlot {
  downloadId: number;
  /** Parsed catalog id, or null if the path didn't fit the
   * `models/<id>/<soc>/<artifactFileName>` shape at all. */
  id: string | null;
  /** Parsed soc segment, or null alongside a null `id`. */
  soc: string | null;
}

/** `staged` is true when the final segment was
 * `<artifactFileName><STAGED_UPDATE_SUFFIX>`; `fileName` is then the ARTIFACT
 * name with the suffix already stripped, so every downstream check (the
 * runtime-vs-filename comparison in particular) sees the artifact this staging
 * file would become on promotion, not the staging name itself. */
function parseModelSlotPath(
  absolutePath: string,
  downloadsRoot: string,
): { id: string; soc: string; fileName: string; staged: boolean } | null {
  const rootPrefix = downloadsRoot.endsWith("/") ? downloadsRoot : `${downloadsRoot}/`;
  if (!absolutePath.startsWith(rootPrefix)) return null;
  const relative = absolutePath.slice(rootPrefix.length);
  const parts = relative.split("/");
  if (parts.length !== 4 || parts[0] !== "models") return null;
  const [, id, soc, lastSegment] = parts;
  if (!id || !soc || !lastSegment) return null;
  const staged = lastSegment.endsWith(STAGED_UPDATE_SUFFIX);
  const fileName = staged ? lastSegment.slice(0, -STAGED_UPDATE_SUFFIX.length) : lastSegment;
  if (fileName !== "model.litertlm" && fileName !== "model.gguf") return null;
  return { id, soc, fileName, staged };
}

/**
 * Whether `(id, soc)` still names a real, currently-selectable slot in
 * `catalog` — `soc` must be `"portable"` or a currently-PINNED variant's
 * soc for that entry. Shared by `findOrphanedDownloads` below (checked
 * against a `listDownloads()` row) and `LocalModelSection.tsx`'s standalone
 * `localStorage`-key sweep (fix round 2, whole-branch review finding #7 —
 * same validity rule, applied independently of whether a download row
 * exists for the key at all).
 */
export function isKnownCatalogSlot(id: string, soc: string, catalog: readonly LocalModelEntry[]): boolean {
  const entry = catalog.find((e) => e.id === id);
  if (!entry) return false;
  const validSocs = new Set<string>(["portable", ...(entry.variants ?? []).filter(isVariantPinned).map((v) => v.soc)]);
  return validSocs.has(soc);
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
    const { id, soc, fileName, staged } = parsed;
    // Guard order matters: isKnownCatalogSlot already handles a missing
    // entry, so it must run BEFORE the `.find()!` below — otherwise an id
    // that's no longer in the catalog at all would throw here instead of
    // being reported as an orphan.
    if (!isKnownCatalogSlot(id, soc, catalog)) {
      orphans.push({ downloadId: row.downloadId, id, soc });
      continue;
    }
    // Runtime comes from the SLOT (`runtimeForSlot`), not the parent entry:
    // a variant may declare a different runtime than its parent (see
    // catalog.ts's `runtimeForSlot` doc comment), and this mismatch check
    // must agree with `modelRelativePath` about which filename a given
    // (id, soc) slot actually resolves to.
    const expected = artifactFileName(runtimeForSlot(catalog.find((e) => e.id === id)!, soc));
    if (fileName !== expected) {
      // A stale filename left behind when an entry/variant switched runtime
      // (e.g. .litertlm on disk for a slot now declared llama-cpp) can never
      // be selected again — treat it as an orphan too. Applies to a staging
      // file just the same: no update flow can promote it onto an artifact
      // name this slot no longer resolves to.
      orphans.push({ downloadId: row.downloadId, id, soc });
      continue;
    }
    if (staged) {
      // Valid slot + valid artifact name: this is an in-flight (or
      // just-completed, not yet promoted) update's staging file. Never reap it
      // here — see the module doc comment's "ONE deliberate exception".
      continue;
    }
  }
  return orphans;
}

/**
 * The downloads-root-relative model file paths this device is expected to keep:
 * for every catalog entry, the path of BOTH its preferHardware=true and =false
 * artifact selection (so toggling `preferHardware` never orphans a still-usable
 * variant). This is the keep-set the local-model extension passes to the
 * file-downloader plugin's generic `sweep_orphaned_files` for its `models/`
 * subtree (`DownloadEngine.sweepOrphanedFiles`), which deletes everything else
 * under `models/` — old on-disk naming schemes, removed catalog entries, other
 * devices' SoC variants. The plugin also preserves any IN-FLIGHT download's
 * file/temp from its request store, but it drops that entry on COMPLETION — so
 * the keep-set below explicitly adds each artifact's staged-update sibling
 * (`<artifact><STAGED_UPDATE_SUFFIX>`) to protect a completed-but-unpromoted
 * update from being swept mid-promotion. See the loop body.
 *
 * Pure and catalog/soc-driven so it can be unit-tested and computed at worker
 * boot without touching the filesystem.
 */
export function modelFileKeepPaths(
  catalog: readonly LocalModelEntry[],
  deviceSoc: DeviceSoc | null,
): string[] {
  const keep = new Set<string>();
  for (const entry of catalog) {
    for (const preferHardware of [true, false]) {
      const artifact = selectArtifact(entry, deviceSoc, preferHardware);
      if (artifact) {
        const rel = modelRelativePath(entry, artifact.soc);
        keep.add(rel);
        // Also keep the staged-update sibling for this exact slot. The plugin's
        // own request-store keep-set does NOT cover it once the download
        // completes (the UIDT engine drops the request-store entry on
        // completion), so without this a worker-boot sweep racing
        // `verifyAndPromoteStagedUpdate`'s multi-gigabyte hash could delete a
        // finished-but-unpromoted update. A re-pin changes the hash, not the
        // runtime, so the staging file always carries the current artifact name
        // plus the suffix. Mirrors `findOrphanedDownloads`, which likewise never
        // reaps a staging file for a still-selectable slot.
        keep.add(rel + STAGED_UPDATE_SUFFIX);
      }
    }
  }
  return [...keep];
}
