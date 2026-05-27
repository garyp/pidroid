// src/agent/mount/layer-dispatcher.ts
//
// Per-layer worker-side fs dispatcher. Consults the snapshot, applies the
// layer's policy, then either dispatches locally to a JS driver or invokes
// Rust's fs commands (which dispatch via Rust's own registry).

import type { invoke as TauriInvoke } from "@tauri-apps/api/core";
import { matchMount } from "./path";
import type { MountSnapshot, DirEntry, FileStats } from "./types";
import type { LayerDispatchPolicy } from "./layer-policy";
import type { JsDriverRegistry } from "./js-driver-registry";

export class LayerDispatcher {
  constructor(
    private snapshot: MountSnapshot,
    private policy: LayerDispatchPolicy,
    private jsDrivers: JsDriverRegistry,
    private invokeFn: typeof TauriInvoke,
  ) {}

  async readFile(path: string, processId?: number): Promise<Uint8Array> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.readFile(rel, { processId });
    }
    const result = await this.invokeFn<string>("fs_read_file", { path });
    return new TextEncoder().encode(result);
  }

  async exists(path: string, processId?: number): Promise<boolean> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.exists(rel, { processId });
    }
    return this.invokeFn<boolean>("fs_exists", { path });
  }

  async stat(path: string, processId?: number): Promise<FileStats> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.stat(rel, { processId });
    }
    const raw = await this.invokeFn<{ is_dir: boolean }>("fs_stat", { path });
    return { is_file: !raw.is_dir, is_dir: raw.is_dir, size: 0, modified_ms: null };
  }

  async readdir(path: string, processId?: number): Promise<DirEntry[]> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.readdir(rel, { processId });
    }
    return this.invokeFn<DirEntry[]>("fs_readdir", { path });
  }

  async writeFile(path: string, content: Uint8Array, processId?: number): Promise<void> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.writeFile(rel, content, { processId });
    }
    await this.invokeFn("fs_write_file", { path, content: new TextDecoder().decode(content) });
  }

  async mkdir(path: string, processId?: number): Promise<void> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.mkdir(rel, { processId });
    }
    await this.invokeFn("fs_mkdir", { path });
  }

  private checkPolicy(kind: string, prefix: string): void {
    if (!this.policy.allows(kind)) {
      throw new Error(
        `path under mount '${prefix}' (kind ${kind}) is not accessible to the ${this.policy.layerName} (denied by policy)`,
      );
    }
  }

  private requireAsyncDriver(id: string, kind: string, prefix: string) {
    const drv = this.jsDrivers.getAsync(id);
    if (!drv) {
      throw new Error(
        `path under mount '${prefix}' (kind ${kind}) cannot be served by the ${this.policy.layerName}: no async impl registered for ${id}`,
      );
    }
    return drv;
  }
}

function kindString(entry: { driver_kind: string; js_driver_id?: string }): string {
  return entry.driver_kind === "js" ? `js:${entry.js_driver_id}` : entry.driver_kind;
}
