import type { PiRpcClient } from "../../pi-rpc/client";
import type { PiRpcEvent } from "../../pi-rpc/types";
import type { A2uiWireMessage } from "./protocol";

interface SurfaceState {
  messages: A2uiWireMessage[];
  version: number;
  deleted: boolean;
  deletedMsg: A2uiWireMessage | undefined;
  listeners: Set<() => void>;
}

export class SurfaceStore {
  private readonly surfaces = new Map<string, SurfaceState>();
  private unsubscribe: (() => void) | undefined;

  attach(client: Pick<PiRpcClient, "subscribe">): void {
    this.unsubscribe?.();
    this.unsubscribe = client.subscribe((event: PiRpcEvent) => {
      if (event.type === "surface_reset") {
        // Zero version (not just clear() below) before notifying: useSyncExternalStore's
        // change handler reads getVersion() synchronously, before clear() runs, to decide
        // whether to schedule a re-render — leaving version stale here would make it
        // compare equal to the last-rendered value and silently skip that re-render.
        for (const [, state] of this.surfaces) {
          state.version = 0;
          for (const l of state.listeners) l();
        }
        this.surfaces.clear();
        return;
      }
      if (event.type !== "surface_op") return;
      const state = this.ensure(event.surfaceId);
      // Intercept deleteSurface for in-chat surfaces (surface- prefix):
      // instead of unmounting, mark soft-deleted so the UI shows the last
      // state read-only. Other surface types (slot:*, overlay:*) are not
      // intercepted — they rely on their own teardown path.
      if (
        event.message.deleteSurface !== undefined &&
        event.surfaceId.startsWith("surface-")
      ) {
        state.deletedMsg = event.message;
        state.deleted = true;
        state.version += 1;
        for (const l of state.listeners) l();
        return;
      }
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
      s = { messages: [], version: 0, deleted: false, deletedMsg: undefined, listeners: new Set() };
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
      if (state.deletedMsg !== undefined) out.push(state.deletedMsg);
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

  /**
   * Returns true if the surface has been soft-deleted via a deleteSurface op.
   * Only meaningful for in-chat surfaces (surface- prefix); slot/overlay surfaces
   * are torn down via their own lifecycle and will always return false here.
   */
  isDeleted(surfaceId: string): boolean {
    return this.surfaces.get(surfaceId)?.deleted ?? false;
  }
}

export const surfaceStore = new SurfaceStore();

export function attachSurfaceStore(client: Pick<PiRpcClient, "subscribe">): void {
  surfaceStore.attach(client);
}
