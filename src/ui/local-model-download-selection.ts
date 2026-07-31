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
 * `needsRedownload` to decide which `ready` entries' on-disk build no
 * longer matches the newly-preferred variant.
 */
import { selectArtifact, type DeviceSoc, type ResolvedArtifact } from "../local-llm/select-variant";
import type { LocalModelEntry } from "../local-llm/catalog";

export interface OnDiskRecord {
  downloadedSha256: string;
}

/**
 * `null` onDisk means "nothing downloaded yet" — that's an initial
 * download, not a *re*download, so this returns `false` regardless of what
 * `preferred` resolves to. A non-null `onDisk` whose `downloadedSha256`
 * differs from `preferred.sha256` means the file on disk was built for a
 * different variant (or the portable build) than the one the current
 * setting now prefers.
 */
export function needsRedownload(onDisk: OnDiskRecord | null, preferred: ResolvedArtifact): boolean {
  return onDisk !== null && onDisk.downloadedSha256 !== preferred.sha256;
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
