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
import type { A2uiWireMessage } from "../src/ui/a2ui/protocol";

describe("ChecklistWidget", () => {
  it("renders a ChildList template of CheckBox rows with bound label/value", () => {
    const ops: { updateComponents?: { components: Array<{ children?: { path?: string }; component?: string }> }; updateDataModel?: { path?: string; value?: unknown } }[] = [];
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
    // autoCommit: seeded items have no mark field
    const seededItems = ops.find((o) => o.updateDataModel?.path === "/items")?.updateDataModel?.value;
    expect((seededItems as Array<{ id: string; label: string; done: boolean }>)[0]).toEqual({ id: "a", label: "A", done: false });
  });

  it("$autoCommit for /items (full array) persists the toggle", () => {
    const ops: { updateDataModel?: { path?: string; value?: unknown } }[] = [];
    const surface = new Surface("surface-e1", (m) => ops.push(m as typeof ops[number]));
    const persist = vi.fn();
    const w = new ChecklistWidget({ listId: "L", items: [{ id: "a", label: "A", done: false }] }, persist);
    w.render(surface);
    ops.length = 0;

    // A2UI sends the full /items array when an ancestor signal fires (checkbox toggle).
    w.onAction({ name: "$autoCommit", surfaceId: "surface-e1", sourceComponentId: "root.tmpl", timestamp: new Date().toISOString(), context: { path: "/items", value: [{ id: "a", label: "A", done: true }] } });

    // autoCommit: widget does NOT call surface.setData — the renderer handles the data model sync
    expect(ops).toHaveLength(0);
    expect(persist).toHaveBeenCalledWith([{ id: "a", label: "A", done: true }]);
  });
});

describe("ChecklistWidget (Phase 3: CheckBox + autoCommit)", () => {
  function makeWidget(items = [
    { id: "a", label: "Buy milk", done: false },
    { id: "b", label: "Walk dog", done: true },
  ]) {
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    const widget = new ChecklistWidget(
      { listId: "l1", items },
      (updated) => { void updated; },
    );
    widget.render(surface);
    return { widget, surface, ops };
  }

  it("render() emits createSurface with sendDataModel: true (autoCommit)", () => {
    const { ops } = makeWidget();
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBe(true);
  });

  it("render() uses CheckBox component (not Button) in the item template", () => {
    const { ops } = makeWidget();
    const uc = ops.find((m) => m.updateComponents !== undefined);
    const types = uc?.updateComponents?.components.map((c) => c.component) ?? [];
    expect(types).toContain("CheckBox");
    expect(types).not.toContain("Button");
  });

  it("onAction('$autoCommit') for /items (full-array path) persists the toggle", () => {
    const persisted: unknown[] = [];
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    const widget = new ChecklistWidget(
      { listId: "l1", items: [{ id: "a", label: "Buy milk", done: false }] },
      (items) => persisted.push(items),
    );
    widget.render(surface);
    ops.length = 0;

    // A2UI notifies ancestor signals, so /items fires with the full array value.
    widget.onAction({
      name: "$autoCommit",
      surfaceId: "s1",
      sourceComponentId: "root.tmpl",
      timestamp: "t",
      context: { path: "/items", value: [{ id: "a", label: "Buy milk", done: true }] },
    });

    expect(persisted).toHaveLength(1);
    expect((persisted[0] as Array<{ done: boolean }>)[0].done).toBe(true);
  });

  it("onAction('$autoCommit') with unrecognized path is a no-op", () => {
    const persisted: unknown[] = [];
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    const widget = new ChecklistWidget(
      { listId: "l1", items: [{ id: "a", label: "Buy milk", done: false }] },
      (items) => persisted.push(items),
    );
    widget.render(surface);
    expect(() =>
      widget.onAction({
        name: "$autoCommit",
        surfaceId: "s1",
        sourceComponentId: "c",
        timestamp: "t",
        context: { path: "/unrelated", value: "ignored" },
      }),
    ).not.toThrow();
    expect(persisted).toHaveLength(0);
  });
});
