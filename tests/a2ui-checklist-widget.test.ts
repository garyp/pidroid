import { describe, it, expect, vi } from "vitest";
import { reconstructItems } from "../src/agent/widgets/checklist/reconstruct";

describe("reconstructItems", () => {
  it("returns the latest display:false snapshot for a listId", () => {
    const history = [
      { role: "custom", customType: "checklist", display: true, details: { listId: "L", items: [{ id: "a", label: "A", done: false }] } },
      { role: "custom", customType: "checklist", display: false, details: { listId: "L", items: [{ id: "a", label: "A", done: true }] } },
      { role: "custom", customType: "checklist", display: false, details: { listId: "OTHER", items: [{ id: "z", label: "Z", done: false }] } },
    ];
    const items = reconstructItems(history, "L");
    expect(items).toEqual([{ id: "a", label: "A", done: true }]);
  });

  it("falls back to the initial display:true items when no snapshot exists", () => {
    const history = [
      { role: "custom", customType: "checklist", display: true, details: { listId: "L", items: [{ id: "a", label: "A", done: false }] } },
    ];
    expect(reconstructItems(history, "L")).toEqual([{ id: "a", label: "A", done: false }]);
  });
});

import { ChecklistWidget } from "../src/agent/widgets/checklist/widget";
import { Surface } from "../src/agent/widgets/surface";

describe("ChecklistWidget", () => {
  it("renders a ChildList template of Button rows with bound mark/label", () => {
    const ops: { updateComponents?: { components: Array<{ children?: { path?: string } }> }; updateDataModel?: { path?: string; value?: unknown } }[] = [];
    const surface = new Surface("surface-e1", (m) => ops.push(m as typeof ops[number]));
    const persist = vi.fn();
    const w = new ChecklistWidget(
      { listId: "L", items: [{ id: "a", label: "A", done: false }] },
      persist,
    );
    w.render(surface);

    const updateComponents = ops.find((o) => o.updateComponents)?.updateComponents;
    expect(updateComponents).toBeDefined();
    const hasTemplate = updateComponents!.components.some(
      (c) => c.children && (c.children as { path?: string }).path === "/items",
    );
    expect(hasTemplate).toBe(true);
    const seededItems = ops.find((o) => o.updateDataModel?.path === "/items")?.updateDataModel?.value;
    expect((seededItems as Array<{ id: string; label: string; done: boolean; mark: string }>)[0]).toEqual({ id: "a", label: "A", done: false, mark: "[ ]" });
  });

  it("toggle flips done, recomputes mark, emits incremental updateDataModel, and persists", () => {
    const ops: { updateDataModel?: { path?: string; value?: unknown } }[] = [];
    const surface = new Surface("surface-e1", (m) => ops.push(m as typeof ops[number]));
    const persist = vi.fn();
    const w = new ChecklistWidget({ listId: "L", items: [{ id: "a", label: "A", done: false }] }, persist);
    w.render(surface);
    ops.length = 0;

    w.onAction({ name: "toggle", surfaceId: "surface-e1", sourceComponentId: "root.tmpl", timestamp: new Date().toISOString(), context: { itemId: "a" } });

    const upd = ops.find((o) => o.updateDataModel);
    expect(upd!.updateDataModel!.path).toBe("/items/0");
    expect(upd!.updateDataModel!.value).toEqual({ id: "a", label: "A", done: true, mark: "[x]" });
    expect(persist).toHaveBeenCalledWith([{ id: "a", label: "A", done: true }]);
  });
});
