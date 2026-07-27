import { getCachedSyncHandle } from "./opfs-fs-root";
import { PATH_SETTINGS_GLOBAL, PATH_SETTINGS_PROJECT } from "../stubs/opfs-paths";

// SettingsStorage and SettingsScope are not re-exported from the main
// @earendil-works/pi-coding-agent package entry. Declare them structurally
// here to match the interface in
// node_modules/@earendil-works/pi-coding-agent/dist/core/settings-manager.d.ts.
type SettingsScope = "global" | "project";

interface SettingsStorage {
  withLock(scope: SettingsScope, fn: (current: string | undefined) => string | undefined): void;
}

function pathParts(path: string): string[] {
  return path.replace(/^\/+/, "").split("/").filter(Boolean);
}

// JSON key for the `preferHardwareAcceleratedModels` app preference, stored
// inside the same "global" scope blob that upstream's SettingsManager reads
// and writes. This is a PiDroid-only key — SettingsManager has no getter for
// it, so it never marks it "modified" and never overwrites it: writes go
// through `persistScopedSettings`, which parses the file fresh, patches only
// its own modified fields, and spreads the rest of the parsed object
// (including unknown keys like this one) back out unchanged. That makes it
// safe for OPFSSettingsStorage to read/write this key directly, independent
// of any AgentSession's settingsManager instance or lifecycle.
const KEY_PREFER_HARDWARE_MODELS = "preferHardwareAcceleratedModels";

// Map each scope to a stable file path inside OPFS. The containing directory
// must also be primed at worker boot before first use. Both scopes are primed
// in worker.ts even though the UI only surfaces the global scope — upstream
// SettingsManager.fromStorage may call withLock on the project scope for
// default-getter lookups.
const SCOPE_TO_PATH: Record<SettingsScope, readonly string[]> = {
  global: pathParts(PATH_SETTINGS_GLOBAL),
  project: pathParts(PATH_SETTINGS_PROJECT),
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
    const handle = getCachedSyncHandle([...parts]);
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

  /**
   * Read the global `preferHardwareAcceleratedModels` app preference.
   *
   * This is a global (not AgentSession-scoped) preference: it must be
   * readable/writable with no active session, so it is stored directly by
   * this class rather than surfaced through upstream's SettingsManager
   * (which has no concept of it). Defaults to `false`.
   */
  getPreferHardwareModels(): boolean {
    let value = false;
    this.withLock("global", (current) => {
      if (current) {
        try {
          const parsed = JSON.parse(current) as Record<string, unknown>;
          value = parsed[KEY_PREFER_HARDWARE_MODELS] === true;
        } catch {
          value = false;
        }
      }
      return undefined; // read-only pass — no write
    });
    return value;
  }

  /** Persist the global `preferHardwareAcceleratedModels` app preference. */
  setPreferHardwareModels(enabled: boolean): void {
    this.withLock("global", (current) => {
      let parsed: Record<string, unknown> = {};
      if (current) {
        try {
          parsed = JSON.parse(current) as Record<string, unknown>;
        } catch {
          parsed = {};
        }
      }
      parsed[KEY_PREFER_HARDWARE_MODELS] = enabled;
      return JSON.stringify(parsed);
    });
  }
}
