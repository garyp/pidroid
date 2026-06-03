import { describe, it, expect, vi } from "vitest";
import { SlotSurfaceStore } from "../src/ui/a2ui/slot-surface-store";
import type { PiRpcEvent } from "../src/pi-rpc/types";

function makeStore() {
  let listener: ((e: PiRpcEvent) => void) = () => {};
  const client = {
    subscribe: vi.fn((cb: (e: PiRpcEvent) => void) => {
      listener = cb;
      return () => { listener = () => {}; };
    }),
  };
  const store = new SlotSurfaceStore();
  store.attach(client);
  return { store, client, emit: (e: PiRpcEvent) => listener(e) };
}

describe("SlotSurfaceStore", () => {
  it("starts empty for all slots", () => {
    const { store } = makeStore();
    expect(store.getSurfacesForSlot("above-chat")).toHaveLength(0);
    expect(store.getSurfacesForSlot("overlay")).toHaveLength(0);
  });

  it("adds a surface on slot_surface_claim", () => {
    const { store, emit } = makeStore();
    emit({ type: "slot_surface_claim", slot: "above-chat", key: "demo", surfaceId: "slot:above-chat:demo" });
    const surfaces = store.getSurfacesForSlot("above-chat");
    expect(surfaces).toHaveLength(1);
    expect(surfaces[0]).toEqual({ key: "demo", surfaceId: "slot:above-chat:demo" });
  });

  it("updates surfaceId if key already claimed in same slot", () => {
    const { store, emit } = makeStore();
    emit({ type: "slot_surface_claim", slot: "header", key: "h", surfaceId: "slot:header:h-v1" });
    emit({ type: "slot_surface_claim", slot: "header", key: "h", surfaceId: "slot:header:h-v2" });
    const surfaces = store.getSurfacesForSlot("header");
    expect(surfaces).toHaveLength(1);
    expect(surfaces[0].surfaceId).toBe("slot:header:h-v2");
  });

  it("removes a surface on slot_surface_release", () => {
    const { store, emit } = makeStore();
    emit({ type: "slot_surface_claim", slot: "footer", key: "f", surfaceId: "slot:footer:f" });
    emit({ type: "slot_surface_release", slot: "footer", key: "f" });
    expect(store.getSurfacesForSlot("footer")).toHaveLength(0);
  });

  it("notifies listeners on claim and release", () => {
    const { store, emit } = makeStore();
    const listener = vi.fn();
    const unsub = store.subscribe(listener);
    emit({ type: "slot_surface_claim", slot: "above-input", key: "x", surfaceId: "slot:above-input:x" });
    expect(listener).toHaveBeenCalledTimes(1);
    emit({ type: "slot_surface_release", slot: "above-input", key: "x" });
    expect(listener).toHaveBeenCalledTimes(2);
    unsub();
    emit({ type: "slot_surface_claim", slot: "above-input", key: "y", surfaceId: "slot:above-input:y" });
    expect(listener).toHaveBeenCalledTimes(2);
  });

  it("increments version on each mutation", () => {
    const { store, emit } = makeStore();
    const v0 = store.getVersion();
    emit({ type: "slot_surface_claim", slot: "sidebar", key: "s", surfaceId: "slot:sidebar:s" });
    expect(store.getVersion()).toBe(v0 + 1);
    emit({ type: "slot_surface_release", slot: "sidebar", key: "s" });
    expect(store.getVersion()).toBe(v0 + 2);
  });

  it("ignores non-slot events", () => {
    const { store, emit } = makeStore();
    const listener = vi.fn();
    store.subscribe(listener);
    // surface_op is not a slot event
    emit({ type: "surface_op", surfaceId: "x", message: {} as never });
    expect(listener).not.toHaveBeenCalled();
    expect(store.getSurfacesForSlot("above-chat")).toHaveLength(0);
  });

  it("detach stops processing events", () => {
    const { store, emit } = makeStore();
    store.detach();
    const listener = vi.fn();
    store.subscribe(listener);
    emit({ type: "slot_surface_claim", slot: "above-chat", key: "d", surfaceId: "slot:above-chat:d" });
    expect(listener).not.toHaveBeenCalled();
  });
});
