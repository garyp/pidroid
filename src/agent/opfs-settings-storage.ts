import { getCachedSyncHandle } from "./opfs-fs-root";

// SettingsStorage and SettingsScope are not re-exported from the main
// @earendil-works/pi-coding-agent package entry. Declare them structurally
// here to match the interface in
// node_modules/@earendil-works/pi-coding-agent/dist/core/settings-manager.d.ts.
type SettingsScope = "global" | "project";

interface SettingsStorage {
  withLock(scope: SettingsScope, fn: (current: string | undefined) => string | undefined): void;
}

// Map each scope to a stable file path inside OPFS. The containing directory
// ("settings") must also be primed at worker boot before first use.
// Only "global" is in use; "project" scope is not surfaced in the UI and no
// prime is allocated for it at worker boot.
const SCOPE_TO_PATH: Partial<Record<SettingsScope, string[]>> = {
  global: ["settings", "global.json"],
};

/**
 * Sync `SettingsStorage` backed by OPFS sync access handles.
 *
 * `withLock` is sync per the upstream interface. OPFS sync handles satisfy
 * that contract as long as each handle has been primed (async-acquired) on
 * the worker thread before the first call. Prime via `primeSyncHandle` in
 * worker.ts before constructing this storage.
 */
export class OPFSSettingsStorage implements SettingsStorage {
  withLock(
    scope: SettingsScope,
    fn: (current: string | undefined) => string | undefined,
  ): void {
    const parts = SCOPE_TO_PATH[scope];
    if (!parts) {
      throw new Error(
        `[OPFSSettingsStorage] scope "${scope}" is not configured in SCOPE_TO_PATH.`,
      );
    }
    const handle = getCachedSyncHandle(parts);
    if (!handle) {
      throw new Error(
        `[OPFSSettingsStorage] sync handle not primed for scope "${scope}". ` +
          `Call primeSyncHandle(${JSON.stringify(parts)}) at worker boot.`,
      );
    }

    const size = handle.getSize();
    let current: string | undefined;
    if (size > 0) {
      const buf = new Uint8Array(size);
      handle.read(buf, { at: 0 });
      current = new TextDecoder().decode(buf);
    }

    const next = fn(current);
    if (next !== undefined) {
      const encoded = new TextEncoder().encode(next);
      handle.truncate(0);
      handle.write(encoded, { at: 0 });
      handle.flush();
    }
  }
}
