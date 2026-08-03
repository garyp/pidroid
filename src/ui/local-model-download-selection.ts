/**
 * Pure "does the on-disk build still match the preferred one?" decision,
 * extracted out of `LocalModelSection.tsx` so it's independently testable
 * (no React, no plugin IPC) — see Task 7 of
 * docs/superpowers/plans/2026-07-25-per-soc-model-selection.md.
 *
 * `LocalModelSection.tsx` persists one `OnDiskRecord` per `(entry, soc)`
 * slot (in `localStorage`, UI-only bookkeeping — never the user-facing
 * SETTING itself, which always goes through the Pi RPC client) once a
 * download for that slot verifies — a device can keep both the portable AND
 * a hardware-optimized build downloaded at once, so `entry.id` alone is no
 * longer a unique key (see
 * docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md).
 * When the `preferHardwareAcceleratedModels` setting toggles, the
 * section recomputes `selectArtifact(...)` for every entry and uses
 * `classifyOnDiskArtifact` to decide which slots have nothing on disk yet.
 * The SAME comparison runs on every boot, per slot, against the CATALOG's
 * currently-pinned hash — see that function's doc comment.
 */
import { selectArtifact, type DeviceSoc, type ResolvedArtifact } from "../local-llm/select-variant";
import type { LocalModelEntry } from "../local-llm/catalog";

export interface OnDiskRecord {
  downloadedSha256: string;
}

/** How a slot's persisted on-disk record relates to what the CATALOG pins for
 * that same slot right now. */
export type OnDiskArtifactState =
  /** Nothing downloaded for this slot yet — an initial download, not an update. */
  | "absent"
  /** The file on disk is the build the catalog currently pins. */
  | "current"
  /** A file IS on disk, but it was verified against a different sha256 than
   * the catalog now pins for this slot — the entry was re-pinned (new HF
   * revision, new quant, new repo) after this device downloaded it. */
  | "stale";

/**
 * The staleness comparison, and the ONLY place it is defined.
 *
 * This compares against `catalogArtifact.sha256` — the hash the catalog pins
 * TODAY — deliberately, and that is the whole point of the function. The
 * on-disk record's `downloadedSha256` is the hash the file was checked against
 * the LAST time it was verified, so comparing the file to itself (which the
 * boot path used to do, via `resolveCompletedState`'s
 * `onDiskRecord?.downloadedSha256 ?? preferred.sha256`) can only ever say
 * "matches" and can never notice a re-pin. `models/<id>/<soc>/model.gguf`
 * encodes no hash, so nothing else about the path or the download row changes
 * when an entry is re-pinned either: this comparison is the only signal there
 * is.
 *
 * Case-insensitive because the two sides do not always come from the same
 * place: a record written after a normal download carries the catalog's own
 * casing, but the boot path can also record a hash it MEASURED (see
 * `reverifyOnDiskFile` in `LocalModelSection.tsx`), and `sha256` returns
 * whatever hex casing the native implementation produces.
 *
 * "stale" deliberately does NOT mean "unusable" and must never be treated as
 * "not downloaded": the file is still there, still verified against the hash
 * it was downloaded for, and still loads. It means "an update is available".
 */
export function classifyOnDiskArtifact(
  onDisk: OnDiskRecord | null,
  catalogArtifact: ResolvedArtifact,
): OnDiskArtifactState {
  if (onDisk === null) return "absent";
  return onDisk.downloadedSha256.toLowerCase() === catalogArtifact.sha256.toLowerCase() ? "current" : "stale";
}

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
