import { describe, it, expect, vi } from "vitest";
import { SurfaceRuntime } from "../src/agent/widgets/surface-runtime";
import type { Theme } from "../src/agent/widgets/slot-runtime";
import type { CustomMessageLite, MessageRendererFactory } from "../src/agent/widgets/widget";

const DARK: Theme = { colorScheme: "dark" };
const LIGHT: Theme = { colorScheme: "light" };

function makeMsg(entryId: string): CustomMessageLite {
  return { entryId, customType: "test", display: true, content: "", details: null };
}

describe("SurfaceRuntime theme", () => {
  it("passes the current theme to factory on materialize", () => {
    const emit = vi.fn();
    const runtime = new SurfaceRuntime(emit);
    runtime.setTheme(DARK);

    const capturedThemes: Theme[] = [];
    const factory: MessageRendererFactory = (_msg, _surface, theme) => {
      capturedThemes.push(theme);
      return { render: vi.fn(), onAction: vi.fn() };
    };
    runtime.registerRenderer("test", factory);
    runtime.materialize(makeMsg("e1"));

    expect(capturedThemes).toEqual([DARK]);
  });

  it("uses the theme at the time of materialize (not registration time)", () => {
    const emit = vi.fn();
    const runtime = new SurfaceRuntime(emit);
    runtime.setTheme(DARK);

    const capturedThemes: Theme[] = [];
    const factory: MessageRendererFactory = (_msg, _surface, theme) => {
      capturedThemes.push(theme);
      return { render: vi.fn(), onAction: vi.fn() };
    };
    runtime.registerRenderer("test", factory);
    runtime.setTheme(LIGHT); // change theme after registration
    runtime.materialize(makeMsg("e1"));

    expect(capturedThemes).toEqual([LIGHT]);
  });
});
