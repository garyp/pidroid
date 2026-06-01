import { describe, it, expect } from "vitest";
import { Surface } from "../src/agent/widgets/surface";
import { Text } from "../src/agent/widgets/tree";
import { SurfaceStore } from "../src/ui/a2ui/surface-store";
import { PIDROID_CATALOG_ID } from "../src/ui/a2ui/protocol";
import type { A2uiWireMessage } from "../src/ui/a2ui/protocol";
import type { PiRpcEvent } from "../src/pi-rpc/types";

describe("Surface.create() autoCommit option", () => {
  function makeSurface() {
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    return { surface, ops };
  }

  it("without options: createSurface has no sendDataModel field", () => {
    const { surface, ops } = makeSurface();
    surface.create(Text("hello"), {});
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBeUndefined();
  });

  it("with { autoCommit: true }: createSurface includes sendDataModel: true", () => {
    const { surface, ops } = makeSurface();
    surface.create(Text("hello"), {}, { autoCommit: true });
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBe(true);
  });

  it("with { autoCommit: false }: sendDataModel field is omitted (wire stays compact)", () => {
    const { surface, ops } = makeSurface();
    surface.create(Text("hello"), {}, { autoCommit: false });
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBeUndefined();
  });

  it("other create() behavior is unchanged: emits createSurface + updateComponents + updateDataModel", () => {
    const { surface, ops } = makeSurface();
    surface.create(Text("hello"), { "/x": 1 }, { autoCommit: true });
    const opKeys = ops.map(
      (m) => Object.keys(m).filter((k) => k !== "version")[0],
    );
    expect(opKeys).toEqual(["createSurface", "updateComponents", "updateDataModel"]);
  });
});

describe("SurfaceStore.getAutoCommit()", () => {
  function makeStore() {
    const store = new SurfaceStore();
    let callback: ((event: PiRpcEvent) => void) = () => {};
    store.attach({ subscribe: (cb) => { callback = cb; return () => {}; } });
    return {
      store,
      push: (msg: A2uiWireMessage) =>
        callback({ type: "surface_op", surfaceId: "s1", message: msg }),
    };
  }

  it("returns false for unknown surface", () => {
    const { store } = makeStore();
    expect(store.getAutoCommit("unknown")).toBe(false);
  });

  it("returns false when createSurface has no sendDataModel field", () => {
    const { store, push } = makeStore();
    push({ version: "v0.9", createSurface: { surfaceId: "s1", catalogId: PIDROID_CATALOG_ID } });
    expect(store.getAutoCommit("s1")).toBe(false);
  });

  it("returns true when createSurface has sendDataModel: true", () => {
    const { store, push } = makeStore();
    push({
      version: "v0.9",
      createSurface: { surfaceId: "s1", catalogId: PIDROID_CATALOG_ID, sendDataModel: true },
    });
    expect(store.getAutoCommit("s1")).toBe(true);
  });
});

describe("SurfaceStore.getDataPaths()", () => {
  function makeStore() {
    const store = new SurfaceStore();
    let callback: ((event: PiRpcEvent) => void) = () => {};
    store.attach({ subscribe: (cb) => { callback = cb; return () => {}; } });
    return {
      store,
      push: (msg: A2uiWireMessage) =>
        callback({ type: "surface_op", surfaceId: "s1", message: msg }),
    };
  }

  it("returns empty array for unknown surface", () => {
    const { store } = makeStore();
    expect(store.getDataPaths("unknown")).toEqual([]);
  });

  it("returns empty array when no updateDataModel messages", () => {
    const { store, push } = makeStore();
    push({ version: "v0.9", createSurface: { surfaceId: "s1", catalogId: PIDROID_CATALOG_ID } });
    expect(store.getDataPaths("s1")).toEqual([]);
  });

  it("returns all paths from updateDataModel messages", () => {
    const { store, push } = makeStore();
    push({ version: "v0.9", updateDataModel: { surfaceId: "s1", path: "/name", value: "" } });
    push({ version: "v0.9", updateDataModel: { surfaceId: "s1", path: "/active", value: false } });
    push({ version: "v0.9", updateDataModel: { surfaceId: "s1", path: "/weight", value: 50 } });
    expect(store.getDataPaths("s1")).toEqual(["/name", "/active", "/weight"]);
  });

  it("omits updateDataModel messages without a path field", () => {
    const { store, push } = makeStore();
    push({ version: "v0.9", updateDataModel: { surfaceId: "s1" } }); // no path
    push({ version: "v0.9", updateDataModel: { surfaceId: "s1", path: "/x", value: 1 } });
    expect(store.getDataPaths("s1")).toEqual(["/x"]);
  });

  it("deduplicates paths — setData for same path multiple times returns it once", () => {
    const { store, push } = makeStore();
    push({ version: "v0.9", updateDataModel: { surfaceId: "s1", path: "/name", value: "" } });
    push({ version: "v0.9", updateDataModel: { surfaceId: "s1", path: "/name", value: "Alice" } });
    push({ version: "v0.9", updateDataModel: { surfaceId: "s1", path: "/active", value: false } });
    expect(store.getDataPaths("s1")).toEqual(["/name", "/active"]);
  });
});
