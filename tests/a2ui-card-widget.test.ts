import { describe, it, expect, vi } from "vitest";
import { CardWidget } from "../src/agent/widgets/card-widget";
import { Surface } from "../src/agent/widgets/surface";
import type { A2uiWireMessage } from "../src/ui/a2ui/protocol";

function createMockSurface() {
  const ops: A2uiWireMessage[] = [];
  const surface = new Surface("test-surface-id", (op) => { ops.push(op); });
  return { surface, ops };
}

function getComponents(ops: A2uiWireMessage[]) {
  const msg = ops.find((op) => op.updateComponents);
  return msg?.updateComponents?.components ?? [];
}

describe("CardWidget", () => {
  it("render emits a createSurface op", () => {
    const { surface, ops } = createMockSurface();
    const widget = new CardWidget({ body: "hello" });
    widget.render(surface);
    expect(ops.some((op) => op.createSurface)).toBe(true);
  });

  it("render includes body text in the component tree", () => {
    const { surface, ops } = createMockSurface();
    const widget = new CardWidget({ body: "hello world" });
    widget.render(surface);
    const components = getComponents(ops);
    const textNode = components.find((c) => c["component"] === "Text" && c["text"] === "hello world");
    expect(textNode).toBeDefined();
  });

  it("render includes title heading when provided", () => {
    const { surface, ops } = createMockSurface();
    const widget = new CardWidget({ title: "PhaseCard", body: "test" });
    widget.render(surface);
    const components = getComponents(ops);
    const heading = components.find((c) => c["component"] === "Text" && c["text"] === "PhaseCard");
    expect(heading).toBeDefined();
    expect(heading?.["variant"]).toBe("h3");
  });

  it("onAction calls onAction callback with event name", () => {
    const { surface } = createMockSurface();
    const onAction = vi.fn();
    const widget = new CardWidget({ body: "test", actions: [{ label: "Close", event: "close" }], onAction });
    widget.render(surface);
    widget.onAction({
      name: "close",
      surfaceId: "test-surface-id",
      sourceComponentId: "btn",
      timestamp: new Date().toISOString(),
      context: {},
    });
    expect(onAction).toHaveBeenCalledOnce();
    expect(onAction).toHaveBeenCalledWith("close");
  });

  it("onAction with unknown event does not throw", () => {
    const { surface } = createMockSurface();
    const widget = new CardWidget({ body: "test" });
    widget.render(surface);
    expect(() =>
      widget.onAction({
        name: "noop",
        surfaceId: "test-surface-id",
        sourceComponentId: "unknown",
        timestamp: new Date().toISOString(),
        context: {},
      }),
    ).not.toThrow();
  });

  it("implements Widget interface (render + onAction present)", () => {
    const widget = new CardWidget({ body: "x" });
    expect(typeof widget.render).toBe("function");
    expect(typeof widget.onAction).toBe("function");
  });
});
