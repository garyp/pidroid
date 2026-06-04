import { describe, it, expect, vi } from "vitest";
import { SlotRuntime } from "../src/agent/widgets/slot-runtime";
import type { Theme, WidgetFactory } from "../src/agent/widgets/slot-runtime";

const DARK: Theme = { colorScheme: "dark" };
const LIGHT: Theme = { colorScheme: "light" };

function makeEmit() { return vi.fn(); }
function makeClaim() { return vi.fn(); }
function makeRelease() { return vi.fn(); }

describe("SlotRuntime.setTheme re-creation", () => {
  it("does not recreate anything when no slots are active", () => {
    const claim = makeClaim();
    const rt = new SlotRuntime(makeEmit(), claim, makeRelease());
    rt.setTheme(LIGHT);
    expect(claim).not.toHaveBeenCalled();
  });

  it("calls dispose on the old widget when theme changes", () => {
    const dispose = vi.fn();
    const factory: WidgetFactory = vi.fn(() => ({ dispose }));
    const rt = new SlotRuntime(makeEmit(), makeClaim(), makeRelease());
    rt.setSlot("sidebar", "main", factory);
    rt.setTheme(LIGHT);
    expect(dispose).toHaveBeenCalledOnce();
  });

  it("creates a new widget with the new theme after setTheme", () => {
    const receivedThemes: Theme[] = [];
    const factory: WidgetFactory = vi.fn((_surface, theme) => {
      receivedThemes.push(theme);
      return {};
    });
    const rt = new SlotRuntime(makeEmit(), makeClaim(), makeRelease());
    rt.setSlot("sidebar", "main", factory);
    rt.setTheme(LIGHT);
    expect(receivedThemes).toEqual([DARK, LIGHT]);
  });

  it("emits a new slot_surface_claim after re-creation", () => {
    const claim = makeClaim();
    const factory: WidgetFactory = vi.fn(() => ({}));
    const rt = new SlotRuntime(makeEmit(), claim, makeRelease());
    rt.setSlot("sidebar", "main", factory);
    claim.mockClear();
    rt.setTheme(LIGHT);
    expect(claim).toHaveBeenCalledOnce();
  });

  it("re-creates all active slots on setTheme", () => {
    const factory = vi.fn(() => ({}));
    const claim = makeClaim();
    const rt = new SlotRuntime(makeEmit(), claim, makeRelease());
    rt.setSlot("header", "h", factory);
    rt.setSlot("footer", "f", factory);
    claim.mockClear();
    rt.setTheme(LIGHT);
    expect(claim).toHaveBeenCalledTimes(2);
  });
});
