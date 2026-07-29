/**
 * Utility functions for checking the download/verification status of local
 * models, shared between `LocalModelSection.tsx` and `SettingsView.tsx`.
 *
 * Uses the same localStorage keys that LocalModelSection writes during
 * `verifyDownloadedFile`, so the check is consistent across the UI.
 */

function verifiedStorageKey(entryId: string, sha256Hex: string): string {
  return `pidroid:localModel:verified:${entryId}:${sha256Hex}`;
}

/**
 * Returns `true` if any verified flag exists for the given entry id,
 * meaning at least one variant of this model has been downloaded and
 * verified on disk. The sha256 in the key is ignored — we only care
 * that *some* verification record exists for this entry.
 */
export function isModelDownloaded(entryId: string): boolean {
  try {
    // Scan localStorage for any key matching this entry id.
    // This is a small set (one catalog entry = a few keys max) so a
    // linear scan is fine.
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i);
      if (key && key.startsWith(verifiedStorageKey(entryId, ""))) {
        return true;
      }
    }
    return false;
  } catch {
    return false;
  }
}
