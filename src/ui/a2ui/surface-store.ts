import type { PiRpcClient } from "../../pi-rpc/client";
import type { PiRpcEvent } from "../../pi-rpc/types";
import type { A2uiWireMessage } from "./protocol";

interface SurfaceState {
  messages: A2uiWireMessage[];
  version: number;
  listeners: Set<() => void>;
}

export class SurfaceStore {
  private readonly surfaces = new Map<string, SurfaceState>();
  private unsubscribe: (() => void) | undefined;

  attach(client: Pick<PiRpcClient, "subscribe">): void {
    this.unsubscribe?.();
    this.unsubscribe = client.subscribe((event: PiRpcEvent) => {
      if (event.type !== "surface_op") return;
      const state = this.ensure(event.surfaceId);
      state.messages.push(event.message);
      state.version += 1;
      for (const l of state.listeners) l();
    });
  }

  detach(): void {
    this.unsubscribe?.();
    this.unsubscribe = undefined;
  }

  private ensure(surfaceId: string): SurfaceState {
    let s = this.surfaces.get(surfaceId);
    if (!s) {
      s = { messages: [], version: 0, listeners: new Set() };
      this.surfaces.set(surfaceId, s);
    }
    return s;
  }

  subscribe(surfaceId: string, listener: () => void): () => void {
    const s = this.ensure(surfaceId);
    s.listeners.add(listener);
    return () => s.listeners.delete(listener);
  }

  getVersion(surfaceId: string): number {
    return this.surfaces.get(surfaceId)?.version ?? 0;
  }

  getMessages(surfaceId: string): A2uiWireMessage[] {
    return this.surfaces.get(surfaceId)?.messages ?? [];
  }

  /**
   * Return all buffered messages across every known surface.
   * Used by the Phase 2 E2E test seam to assert op-type invariants without
   * knowing the surfaceId in advance. Returns a flat array in arrival order
   * per surface (surface ordering is iteration order of the internal Map).
   */
  getAllMessages(): A2uiWireMessage[] {
    const out: A2uiWireMessage[] = [];
    for (const state of this.surfaces.values()) {
      out.push(...state.messages);
    }
    return out;
  }

  getAutoCommit(surfaceId: string): boolean {
    const messages = this.surfaces.get(surfaceId)?.messages ?? [];
    const csMsg = messages.find((m) => m.createSurface !== undefined);
    return csMsg?.createSurface?.sendDataModel === true;
  }

  getDataPaths(surfaceId: string): string[] {
    const messages = this.surfaces.get(surfaceId)?.messages ?? [];
    const seen = new Set<string>();
    for (const m of messages) {
      if (m.updateDataModel?.path !== undefined) seen.add(m.updateDataModel.path);
    }
    return [...seen];
  }
}

export const surfaceStore = new SurfaceStore();

export function attachSurfaceStore(client: Pick<PiRpcClient, "subscribe">): void {
  surfaceStore.attach(client);
}
