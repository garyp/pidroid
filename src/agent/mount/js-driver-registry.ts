// src/agent/mount/js-driver-registry.ts
import type { JsFsDriver, JsFsDriverSync } from "./js-driver";

export class JsDriverRegistry {
  private async_ = new Map<string, JsFsDriver>();
  private sync = new Map<string, JsFsDriverSync>();
  private frozen = false;

  registerAsync(id: string, driver: JsFsDriver): void {
    this.ensureMutable();
    if (this.async_.has(id)) throw new Error(`duplicate async driver registration: ${id}`);
    this.async_.set(id, driver);
  }

  registerSync(id: string, driver: JsFsDriverSync): void {
    this.ensureMutable();
    if (this.sync.has(id)) throw new Error(`duplicate sync driver registration: ${id}`);
    this.sync.set(id, driver);
  }

  getAsync(id: string): JsFsDriver | undefined { return this.async_.get(id); }
  getSync(id: string): JsFsDriverSync | undefined { return this.sync.get(id); }

  freeze(): void { this.frozen = true; }

  private ensureMutable(): void {
    if (this.frozen) throw new Error("JsDriverRegistry is frozen; cannot register more drivers");
  }
}

// ---------------------------------------------------------------------------
// Module-level current-registry singleton
//
// The worker boot calls `setJsDriverRegistry(reg)` after constructing the
// registry; layer-1's `src/stubs/node-fs.ts` dispatcher and other layers
// retrieve it via `getJsDriverRegistry()`.  Splitting the storage from the
// class lets the dispatcher avoid an import cycle through worker.ts.
// ---------------------------------------------------------------------------

let CURRENT: JsDriverRegistry | null = null;

export function setJsDriverRegistry(reg: JsDriverRegistry | null): void {
  CURRENT = reg;
}

export function getJsDriverRegistry(): JsDriverRegistry {
  if (!CURRENT) {
    throw new Error(
      "JsDriverRegistry not initialized — call setJsDriverRegistry at worker boot",
    );
  }
  return CURRENT;
}
