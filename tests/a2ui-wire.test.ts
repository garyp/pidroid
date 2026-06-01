import { describe, it, expect } from "vitest";
import {
  createSurfaceMsg,
  updateComponentsMsg,
  updateDataModelMsg,
  deleteSurfaceMsg,
} from "../src/ui/a2ui/wire";
import { PIDROID_CATALOG_ID, type ComponentNode } from "../src/ui/a2ui/protocol";
import type { PiRpcEvent, PiRpcCommand } from "../src/pi-rpc/types";
import type { A2uiActionMessage } from "../src/ui/a2ui/protocol";
import { pidroidCatalog, PIDROID_CATALOG_TYPES } from "../src/ui/a2ui/catalog";

describe("a2ui wire builders", () => {
  it("createSurface carries surfaceId + catalogId, no root/theme/sendDataModel", () => {
    const m = createSurfaceMsg("s1", PIDROID_CATALOG_ID);
    expect(m.version).toBe("v0.9");
    expect(m.createSurface).toEqual({ surfaceId: "s1", catalogId: PIDROID_CATALOG_ID });
  });
  it("updateComponents carries a flat component array", () => {
    const comps: ComponentNode[] = [
      { id: "root", component: "Column", children: ["t1"] },
      { id: "t1", component: "Text", text: "hello" },
    ];
    const m = updateComponentsMsg("s1", comps);
    expect(m.updateComponents).toEqual({ surfaceId: "s1", components: comps });
    // flat shape: discriminator is a sibling of props, no componentProperties wrapper
    expect(JSON.stringify(m)).not.toContain("componentProperties");
  });
  it("updateDataModel uses `value` (not v0.8 `contents`)", () => {
    const m = updateDataModelMsg("s1", "/items/0/done", true);
    expect(m.updateDataModel).toEqual({ surfaceId: "s1", path: "/items/0/done", value: true });
    expect(JSON.stringify(m)).not.toContain("contents");
  });
  it("deleteSurface carries just surfaceId", () => {
    expect(deleteSurfaceMsg("s1").deleteSurface).toEqual({ surfaceId: "s1" });
  });
});

describe("surface-op Pi RPC payloads", () => {
  it("surface_op event wraps an A2uiWireMessage", () => {
    const ev: PiRpcEvent = { type: "surface_op", surfaceId: "s1", message: createSurfaceMsg("s1", PIDROID_CATALOG_ID) };
    expect(ev.type).toBe("surface_op");
    expect(ev.surfaceId).toBe("s1");
    expect(ev.message.createSurface?.surfaceId).toBe("s1");
  });
  it("surface_action command wraps an A2uiActionMessage", () => {
    const action: A2uiActionMessage = { name: "toggle", surfaceId: "s1", sourceComponentId: "row", timestamp: new Date().toISOString(), context: { itemId: 1 } };
    const cmd: PiRpcCommand = { id: "cmd-1", type: "surface_action", action };
    expect(cmd.type).toBe("surface_action");
    expect(cmd.action.name).toBe("toggle");
  });
});

describe("pidroidCatalog", () => {
  it("is registered under the PiDroid URN and exposes the Phase 1 primitives", () => {
    expect(pidroidCatalog.id).toBe(PIDROID_CATALOG_ID);
    for (const type of PIDROID_CATALOG_TYPES) {
      expect(pidroidCatalog.components.has(type)).toBe(true);
    }
  });
});
