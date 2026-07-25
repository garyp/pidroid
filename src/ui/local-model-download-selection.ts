/**
 * Pure "does the on-disk build still match the preferred one?" decision,
 * extracted out of `LocalModelSection.tsx` so it's independently testable
 * (no React, no plugin IPC) — see Task 7 of
 * docs/superpowers/plans/2026-07-25-per-soc-model-selection.md.
 *
 * `LocalModelSection.tsx` persists one `OnDiskRecord` per catalog entry (in
 * `localStorage`, UI-only bookkeeping — never the user-facing SETTING
 * itself, which always goes through the Pi RPC client) once a download
 * verifies. When the `preferHardwareAcceleratedModels` setting toggles, the
 * section recomputes `selectArtifact(...)` for every entry and uses
 * `needsRedownload` to decide which `ready` entries' on-disk build no
 * longer matches the newly-preferred variant.
 */
import type { ResolvedArtifact } from "../local-llm/select-variant";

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
