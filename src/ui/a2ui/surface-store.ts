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
}

export const surfaceStore = new SurfaceStore();

export function attachSurfaceStore(client: Pick<PiRpcClient, "subscribe">): void {
  surfaceStore.attach(client);
}
