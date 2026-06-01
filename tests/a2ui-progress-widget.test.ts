import { describe, it, expect, vi } from "vitest";
import { ProgressWidget } from "../src/agent/widgets/progress-widget";
import { Surface } from "../src/agent/widgets/surface";

describe("ProgressWidget", () => {
  function makeSurface(): { surface: Surface; ops: unknown[] } {
    const ops: unknown[] = [];
    const surface = new Surface("surface-p1", (m) => ops.push(m));
    return { surface, ops };
  }

  it("render() emits createSurface + updateComponents + updateDataModel (seed)", () => {
    const { surface, ops } = makeSurface();
    const w = new ProgressWidget({
      title: "Processing",
      iconName: "schedule",
    });
    w.render(surface);

    const opNames = ops.map((o) => Object.keys(o as object).filter((k) => k !== "version")[0]);
    expect(opNames).toContain("createSurface");
    expect(opNames).toContain("updateComponents");
    expect(opNames).toContain("updateDataModel"); // seeds /progress = 0
  });

  it("render() includes a ProgressBar node in the component tree", () => {
    const { surface, ops } = makeSurface();
    const w = new ProgressWidget({ title: "Working", iconName: "hourglass_empty" });
    w.render(surface);

    const updateComponents = ops.find(
      (o) => (o as { updateComponents?: unknown }).updateComponents,
    ) as { updateComponents: { components: Array<{ component: string }> } };
    const hasProgressBar = updateComponents.updateComponents.components.some(
      (c) => c.component === "ProgressBar",
    );
    expect(hasProgressBar).toBe(true);
  });

  it("advance() emits a single updateDataModel for /progress with no updateComponents", () => {
    const { surface, ops } = makeSurface();
    const w = new ProgressWidget({ title: "T", iconName: "check" });
    w.render(surface);
    ops.length = 0; // clear setup ops

    w.advance(0.5);

    expect(ops).toHaveLength(1);
    const op = ops[0] as { updateDataModel?: { path: string; value: unknown } };
    expect(op.updateDataModel?.path).toBe("/progress");
    expect(op.updateDataModel?.value).toBe(0.5);
  });

  it("advance() clamps value to [0, 1]", () => {
    const { surface, ops } = makeSurface();
    const w = new ProgressWidget({ title: "T", iconName: "check" });
    w.render(surface);
    ops.length = 0;

    w.advance(1.5); // over-limit
    const op = ops[0] as { updateDataModel?: { value: unknown } };
    expect(op.updateDataModel?.value).toBe(1);

    ops.length = 0;
    w.advance(-0.1); // under-limit
    const op2 = ops[0] as { updateDataModel?: { value: unknown } };
    expect(op2.updateDataModel?.value).toBe(0);
  });

  it("onAction is a no-op (ProgressWidget has no interactions)", () => {
    const { surface } = makeSurface();
    const w = new ProgressWidget({ title: "T", iconName: "check" });
    w.render(surface);
    // Should not throw even though ProgressWidget has no action handlers.
    expect(() =>
      w.onAction({ name: "anything", surfaceId: "s", sourceComponentId: "c", timestamp: "t", context: {} }),
    ).not.toThrow();
  });
});
