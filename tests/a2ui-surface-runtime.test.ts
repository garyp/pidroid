import { describe, it, expect, vi } from "vitest";
import { SurfaceRuntime } from "../src/agent/widgets/surface-runtime";
import { Surface } from "../src/agent/widgets/surface";
import { Column, Text } from "../src/agent/widgets/tree";
import type { Widget } from "../src/agent/widgets/widget";
import { surfaceIdForEntry } from "../src/ui/a2ui/protocol";

function makeWidget(spy: { actions: unknown[] }): Widget {
  return {
    render(surface: Surface) {
      surface.create(Column({ children: [Text("hi")] }), { "/title": "hi" });
    },
    onAction(action) {
      spy.actions.push(action);
    },
  };
}

describe("SurfaceRuntime", () => {
  it("materialize runs the factory for a registered customType and paints", () => {
    const emit = vi.fn();
    const rt = new SurfaceRuntime(emit);
    rt.registerRenderer("checklist", () => makeWidget({ actions: [] }));

    rt.materialize({ entryId: "e1", customType: "checklist", display: true, details: {}, content: "" });

    const sid = surfaceIdForEntry("e1");
    expect(emit.mock.calls[0][0].createSurface.surfaceId).toBe(sid);
  });

  it("skips display:false entries (no duplicate surface)", () => {
    const emit = vi.fn();
    const rt = new SurfaceRuntime(emit);
    rt.registerRenderer("checklist", () => makeWidget({ actions: [] }));
    rt.materialize({ entryId: "e1", customType: "checklist", display: false, details: {}, content: "" });
    expect(emit).not.toHaveBeenCalled();
  });

  it("routes a client action to the owning widget by surfaceId", () => {
    const emit = vi.fn();
    const rt = new SurfaceRuntime(emit);
    const spy = { actions: [] as unknown[] };
    rt.registerRenderer("checklist", () => makeWidget(spy));
    rt.materialize({ entryId: "e1", customType: "checklist", display: true, details: {}, content: "" });

    const sid = surfaceIdForEntry("e1");
    rt.dispatchAction({
      name: "toggle",
      surfaceId: sid,
      sourceComponentId: "root.0",
      timestamp: "2026-01-01T00:00:00.000Z",
      context: { itemId: "a" },
    });
    expect(spy.actions).toHaveLength(1);
  });

  it("warns and drops an action for an unknown surfaceId", () => {
    const emit = vi.fn();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const rt = new SurfaceRuntime(emit);
    rt.dispatchAction({
      name: "toggle",
      surfaceId: "surface-nope",
      sourceComponentId: "x",
      timestamp: "2026-01-01T00:00:00.000Z",
      context: {},
    });
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });

  it("is idempotent: second materialize for same entryId is a no-op", () => {
    const emit = vi.fn();
    const rt = new SurfaceRuntime(emit);
    rt.registerRenderer("checklist", () => makeWidget({ actions: [] }));
    rt.materialize({ entryId: "e1", customType: "checklist", display: true, details: {}, content: "" });
    emit.mockClear();
    rt.materialize({ entryId: "e1", customType: "checklist", display: true, details: {}, content: "" });
    expect(emit).not.toHaveBeenCalled();
  });
});
