import { describe, it, expect } from "vitest";
import { SurfaceStore } from "../src/ui/a2ui/surface-store";
import type { PiRpcEvent } from "../src/pi-rpc/types";

function fakeClient() {
  let handler: ((e: PiRpcEvent) => void) | undefined;
  return {
    subscribe: (h: (e: PiRpcEvent) => void) => { handler = h; return () => { handler = undefined; }; },
    emit: (e: PiRpcEvent) => handler?.(e),
  };
}

describe("SurfaceStore", () => {
  it("buffers surface_op events per surfaceId and bumps version", () => {
    const client = fakeClient();
    const store = new SurfaceStore();
    store.attach(client as any);

    let notified = 0;
    store.subscribe("surface-e1", () => { notified++; });

    client.emit({ type: "surface_op", surfaceId: "surface-e1", message: { version: "v0.9", createSurface: { surfaceId: "surface-e1", catalogId: "urn:pidroid:catalog:v1" } } } as PiRpcEvent);
    client.emit({ type: "surface_op", surfaceId: "surface-e1", message: { version: "v0.9", updateDataModel: { surfaceId: "surface-e1", path: "/items", value: [] } } } as PiRpcEvent);

    expect(notified).toBe(2);
    expect(store.getMessages("surface-e1")).toHaveLength(2);
    expect(store.getMessages("surface-e2")).toHaveLength(0);
  });

  it("delivers buffered ops to a late subscriber", () => {
    const client = fakeClient();
    const store = new SurfaceStore();
    store.attach(client as any);
    client.emit({ type: "surface_op", surfaceId: "surface-e1", message: { version: "v0.9", createSurface: { surfaceId: "surface-e1", catalogId: "urn:pidroid:catalog:v1" } } } as PiRpcEvent);
    const messages = store.getMessages("surface-e1");
    expect(messages).toHaveLength(1);
  });

  it("ignores non-surface_op events", () => {
    const client = fakeClient();
    const store = new SurfaceStore();
    store.attach(client as any);
    client.emit({ type: "agent_start" } as PiRpcEvent);
    expect(store.getMessages("surface-e1")).toHaveLength(0);
  });
});
