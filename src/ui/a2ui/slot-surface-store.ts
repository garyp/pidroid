import type { PiRpcClient } from "../../pi-rpc/client";
import type { PiRpcEvent, SurfaceSlot } from "../../pi-rpc/types";
import type { OverlayOptions } from "../../agent/widgets/slot-runtime";

export interface SlotEntry {
  key: string;
  surfaceId: string;
  options?: OverlayOptions;
}

const EMPTY_ENTRIES: ReadonlyArray<SlotEntry> = [];

export class SlotSurfaceStore {
  private readonly slotCache = new Map<SurfaceSlot, SlotEntry[]>();
  private version = 0;
  private readonly listeners = new Set<() => void>();
  private unsubscribe: (() => void) | undefined;

  attach(client: Pick<PiRpcClient, "subscribe">): void {
    this.unsubscribe?.();
    this.unsubscribe = client.subscribe((event: PiRpcEvent) => {
      if (event.type === "slot_surface_claim") {
        const { slot, key, surfaceId, options } = event;
        const existing = this.slotCache.get(slot) ?? [];
        const idx = existing.findIndex((e) => e.key === key);
        const updated = [...existing];
        if (idx >= 0) updated[idx] = { key, surfaceId, options };
        else updated.push({ key, surfaceId, options });
        this.slotCache.set(slot, updated);
        this.version++;
        for (const l of this.listeners) l();
      } else if (event.type === "slot_surface_release") {
        const { slot, key } = event;
        const updated = (this.slotCache.get(slot) ?? []).filter((e) => e.key !== key);
        this.slotCache.set(slot, updated);
        this.version++;
        for (const l of this.listeners) l();
      }
    });
  }

  detach(): void {
    this.unsubscribe?.();
    this.unsubscribe = undefined;
  }

  reset(): void {
    this.slotCache.clear();
    this.version++;
    for (const l of this.listeners) l();
  }

  getSurfacesForSlot(slot: SurfaceSlot): ReadonlyArray<SlotEntry> {
    return this.slotCache.get(slot) ?? EMPTY_ENTRIES;
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  getVersion(): number {
    return this.version;
  }
}

export const slotSurfaceStore = new SlotSurfaceStore();

export function attachSlotSurfaceStore(client: Pick<PiRpcClient, "subscribe">): void {
  slotSurfaceStore.attach(client);
}
