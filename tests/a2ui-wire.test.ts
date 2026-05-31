import { describe, it, expect } from "vitest";
import {
  createSurfaceMsg,
  updateComponentsMsg,
  updateDataModelMsg,
  deleteSurfaceMsg,
} from "../src/ui/a2ui/wire";
import { PIDROID_CATALOG_ID, type ComponentNode } from "../src/ui/a2ui/protocol";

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
