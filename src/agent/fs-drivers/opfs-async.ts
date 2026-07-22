// src/agent/fs-drivers/opfs-async.ts
//
// AsyncOpfsDriver — the layer-2 (async) face of an OPFS mount. Layer 2 (the
// agent's file tools) dispatches through LayerDispatcher, which needs an async
// JsFsDriver. This wraps the sync OpfsDriver: it primes the sync handle (so a
// brand-new file gets a real OPFS backing) and delegates to the sync methods.
import { primeSyncHandle } from "../opfs-fs-root";
import type { OpfsDriver } from "./opfs";
import type { JsFsDriver } from "../mount/js-driver";
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "../mount/types";

export class AsyncOpfsDriver implements JsFsDriver {
  readonly kind = "js:opfs";
  readonly capabilities: Capabilities;

  // `mountPrefix` isn't read by any method (all path joining is delegated to
  // `sync`), so it's kept as a plain constructor parameter rather than a
  // stored `private readonly` property — the latter trips
  // `noUnusedLocals`/TS6138 since nothing ever reads `this.mountPrefix`.
  constructor(mountPrefix: string, private readonly sync: OpfsDriver) {
    void mountPrefix;
    this.capabilities = sync.capabilities;
  }

  private async prime(rel: string): Promise<void> {
    try {
      await primeSyncHandle(this.sync.absoluteParts(rel));
    } catch {
      // OPFS unavailable (node test env) — sync driver falls back to the
      // deferred-write/shadow path, mirroring unlinkSyncRaw's best-effort guard.
    }
  }

  async readFile(rel: string, _ctx: FsCallContext): Promise<Uint8Array> {
    await this.prime(rel);
    return this.sync.readFileSync(rel, {});
  }

  async writeFile(rel: string, content: Uint8Array, _ctx: FsCallContext): Promise<void> {
    await this.prime(rel);
    this.sync.writeFileSyncRaw(rel, content);
  }

  async exists(rel: string, _ctx: FsCallContext): Promise<boolean> {
    return this.sync.existsSync(rel, {});
  }

  async stat(rel: string, _ctx: FsCallContext): Promise<FileStats> {
    return this.sync.statSync(rel, {});
  }

  async readdir(rel: string, _ctx: FsCallContext): Promise<DirEntry[]> {
    return this.sync.readdirSync(rel, {});
  }

  async mkdir(rel: string, _ctx: FsCallContext): Promise<void> {
    this.sync.mkdirSyncRaw(rel, { recursive: true });
  }

  async unlink(rel: string, _ctx: FsCallContext): Promise<void> {
    this.sync.unlinkSyncRaw(rel);
  }
}
