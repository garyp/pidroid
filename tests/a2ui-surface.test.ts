import { describe, it, expect, vi } from "vitest";
import { Surface } from "../src/agent/widgets/surface";
import { Column, Text } from "../src/agent/widgets/tree";
import { PIDROID_CATALOG_ID } from "../src/ui/a2ui/protocol";

describe("Surface", () => {
  it("create() emits createSurface then updateComponents with a root", () => {
    const emit = vi.fn();
    const s = new Surface("surface-e1", emit);
    s.create(Column({ children: [Text("Hello")] }), { "/title": "Hello" });

    expect(emit).toHaveBeenCalledTimes(3); // createSurface + updateComponents + updateDataModel for /title
    expect(emit.mock.calls[0][0]).toEqual({
      version: "v0.9",
      createSurface: { surfaceId: "surface-e1", catalogId: PIDROID_CATALOG_ID },
    });
    const second = emit.mock.calls[1][0];
    expect(second.updateComponents.surfaceId).toBe("surface-e1");
    expect(second.updateComponents.components.some((c: { id: string }) => c.id === "root")).toBe(true);
  });

  it("setData() emits an incremental updateDataModel with `value`", () => {
    const emit = vi.fn();
    const s = new Surface("surface-e1", emit);
    s.create(Column({ children: [Text("x")] }), {});
    emit.mockClear();
    s.setData("/items/0", { id: "a", done: true });
    expect(emit).toHaveBeenCalledTimes(1);
    expect(emit.mock.calls[0][0]).toEqual({
      version: "v0.9",
      updateDataModel: { surfaceId: "surface-e1", path: "/items/0", value: { id: "a", done: true } },
    });
  });

  it("delete() emits deleteSurface", () => {
    const emit = vi.fn();
    const s = new Surface("surface-e1", emit);
    s.delete();
    expect(emit).toHaveBeenCalledWith({ version: "v0.9", deleteSurface: { surfaceId: "surface-e1" } });
  });
});
