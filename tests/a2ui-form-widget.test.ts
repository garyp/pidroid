import { describe, it, expect, vi } from "vitest";
import { FormWidget } from "../src/agent/widgets/form-widget";
import { Surface } from "../src/agent/widgets/surface";
import type { A2uiWireMessage, A2uiActionMessage } from "../src/ui/a2ui/protocol";

describe("FormWidget", () => {
  function makeSurface() {
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    return { surface, ops };
  }

  it("render() emits createSurface with sendDataModel: true (autoCommit)", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "Test Form" });
    w.render(surface);
    const cs = ops.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBe(true);
  });

  it("render() component tree includes CheckBox, TextField, ChoicePicker, DateTimeInput, Slider, Button", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "Test" });
    w.render(surface);
    const uc = ops.find((m) => m.updateComponents !== undefined);
    const types = uc?.updateComponents?.components.map((c) => c.component) ?? [];
    expect(types).toContain("CheckBox");
    expect(types).toContain("TextField");
    expect(types).toContain("ChoicePicker");
    expect(types).toContain("DateTimeInput");
    expect(types).toContain("Slider");
    expect(types).toContain("Button");
  });

  it("render() seeds data model with /name, /active, /priority, /date, /weight", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "T" });
    w.render(surface);
    const paths = ops
      .filter((m) => m.updateDataModel !== undefined)
      .map((m) => m.updateDataModel?.path);
    expect(paths).toContain("/name");
    expect(paths).toContain("/active");
    expect(paths).toContain("/priority");
    expect(paths).toContain("/date");
    expect(paths).toContain("/weight");
  });

  it("onAction('$autoCommit') calls surface.setData with path+value (SC2-SC5)", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "T" });
    w.render(surface);
    ops.length = 0;

    const action: A2uiActionMessage = {
      name: "$autoCommit",
      surfaceId: "s1",
      sourceComponentId: "root.1",
      timestamp: "2026-06-01T00:00:00.000Z",
      context: { path: "/name", value: "Alice" },
    };
    w.onAction(action);

    expect(ops).toHaveLength(1);
    const update = ops[0] as { updateDataModel?: { path?: string; value?: unknown } };
    expect(update.updateDataModel?.path).toBe("/name");
    expect(update.updateDataModel?.value).toBe("Alice");
  });

  it("onAction('submit') calls onSubmit with current snapshot and deletes surface (SC7)", () => {
    const { surface, ops } = makeSurface();
    let submitted: Record<string, unknown> | null = null;
    const w = new FormWidget({
      title: "T",
      onSubmit: (data) => { submitted = data; },
    });
    w.render(surface);

    w.onAction({
      name: "$autoCommit",
      surfaceId: "s1",
      sourceComponentId: "c",
      timestamp: "t",
      context: { path: "/name", value: "Bob" },
    });

    ops.length = 0;
    w.onAction({
      name: "submit",
      surfaceId: "s1",
      sourceComponentId: "btn",
      timestamp: "t",
      context: {},
    });

    expect(submitted).not.toBeNull();
    expect(submitted?.["/name"]).toBe("Bob");
    expect(submitted?.["/active"]).toBe(false);
    expect(submitted?.["/priority"]).toEqual(["low"]);
    expect(submitted?.["/date"]).toBe("");
    expect(submitted?.["/weight"]).toBe(50);
    const deleted = ops.some((m) => m.deleteSurface !== undefined);
    expect(deleted).toBe(true);
  });

  it("onAction('submit') with no onSubmit does not throw and still deletes surface", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "T" });
    w.render(surface);
    ops.length = 0;
    expect(() =>
      w.onAction({
        name: "submit",
        surfaceId: "s1",
        sourceComponentId: "btn",
        timestamp: "t",
        context: {},
      }),
    ).not.toThrow();
    const deleted = ops.some((m) => m.deleteSurface !== undefined);
    expect(deleted).toBe(true);
  });

  it("onAction for unknown event is a no-op (no throw)", () => {
    const { surface } = makeSurface();
    const w = new FormWidget({ title: "T" });
    w.render(surface);
    expect(() =>
      w.onAction({
        name: "unknown",
        surfaceId: "s1",
        sourceComponentId: "c",
        timestamp: "t",
        context: {},
      }),
    ).not.toThrow();
  });

  it("render() with initialData seeds the data model from it instead of the built-in defaults", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "T", initialData: { "/name": "Alice", "/weight": 75 } });
    w.render(surface);
    const paths = ops
      .filter((m) => m.updateDataModel !== undefined)
      .map((m) => [m.updateDataModel?.path, m.updateDataModel?.value]);
    expect(paths).toContainEqual(["/name", "Alice"]);
    expect(paths).toContainEqual(["/weight", 75]);
    // Keys not present in initialData still fall back to the built-in default.
    expect(paths).toContainEqual(["/active", false]);
  });

  it("render() with submitted:true immediately deletes the surface (no live/resubmittable window)", () => {
    const { surface, ops } = makeSurface();
    const onSubmit = vi.fn();
    const w = new FormWidget({
      title: "T",
      initialData: { "/name": "Bob" },
      submitted: true,
      onSubmit,
    });
    w.render(surface);
    const deleted = ops.some((m) => m.deleteSurface !== undefined);
    expect(deleted).toBe(true);
    // Reconstruction is not a new submission — onSubmit must not fire.
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("render() without submitted does not delete the surface", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "T" });
    w.render(surface);
    const deleted = ops.some((m) => m.deleteSurface !== undefined);
    expect(deleted).toBe(false);
  });
});

describe("FormWidget Phase 4 — required check on name field", () => {
  function makeSurface() {
    const ops: A2uiWireMessage[] = [];
    const surface = new Surface("s1", (m) => ops.push(m));
    return { surface, ops };
  }

  it("render() component tree contains checks on the TextField node (SC4)", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "Test" });
    w.render(surface);
    const uc = ops.find((m) => m.updateComponents !== undefined);
    const textField = uc?.updateComponents?.components.find(
      (c) => c.component === "TextField",
    );
    expect(textField).toBeDefined();
    const tf = textField as { checks?: unknown[] };
    expect(Array.isArray(tf.checks)).toBe(true);
    expect(tf.checks!.length).toBeGreaterThan(0);
  });

  it("the required check condition targets /name path", () => {
    const { surface, ops } = makeSurface();
    const w = new FormWidget({ title: "Test" });
    w.render(surface);
    const uc = ops.find((m) => m.updateComponents !== undefined);
    const textField = uc?.updateComponents?.components.find(
      (c) => c.component === "TextField",
    );
    const check = (textField as { checks?: Array<{ condition?: unknown; message?: string }> })
      ?.checks?.[0];
    expect(check?.message).toBeTruthy();
    const condStr = JSON.stringify(check?.condition ?? {});
    expect(condStr).toContain("/name");
  });
});
