import { describe, it, expect, vi } from "vitest";
import type { PiRpcCommand } from "../src/pi-rpc/types";
import { SlotRuntime } from "../src/agent/widgets/slot-runtime";
import type { Theme, WidgetFactory } from "../src/agent/widgets/slot-runtime";

describe("a2ui_theme_changed Pi RPC command type", () => {
  it("accepts colorScheme: dark", () => {
    const cmd: PiRpcCommand = { id: "x", type: "a2ui_theme_changed", colorScheme: "dark" };
    expect(cmd.type).toBe("a2ui_theme_changed");
    expect((cmd as { colorScheme: string }).colorScheme).toBe("dark");
  });

  it("accepts colorScheme: light", () => {
    const cmd: PiRpcCommand = { id: "x", type: "a2ui_theme_changed", colorScheme: "light" };
    expect((cmd as { colorScheme: string }).colorScheme).toBe("light");
  });
});

describe("SlotRuntime theme threading", () => {
  const makeRuntime = () => {
    const emitOp = vi.fn();
    const emitClaim = vi.fn();
    const emitRelease = vi.fn();
    return { runtime: new SlotRuntime(emitOp, emitClaim, emitRelease), emitClaim, emitRelease };
  };

  it("default theme is { colorScheme: 'dark' }", () => {
    const { runtime } = makeRuntime();
    const received: Theme[] = [];
    const factory: WidgetFactory = (_surface, theme) => { received.push(theme); return {}; };
    runtime.setSlot("above-chat", "test", factory);
    expect(received[0]).toEqual({ colorScheme: "dark" });
  });

  it("setTheme updates the theme passed to subsequent factory calls", () => {
    const { runtime } = makeRuntime();
    runtime.setTheme({ colorScheme: "light" });
    const received: Theme[] = [];
    const factory: WidgetFactory = (_surface, theme) => { received.push(theme); return {}; };
    runtime.setSlot("above-chat", "test", factory);
    expect(received[0]).toEqual({ colorScheme: "light" });
  });

  it("theme change does not affect already-running widgets", () => {
    const { runtime } = makeRuntime();
    const received: Theme[] = [];
    const factory: WidgetFactory = (_surface, theme) => { received.push(theme); return {}; };
    runtime.setSlot("above-chat", "test", factory);
    expect(received[0]).toEqual({ colorScheme: "dark" });
    runtime.setTheme({ colorScheme: "light" });
    expect(received).toHaveLength(1);
  });

  it("custom overlay factory also receives current theme", () => {
    const { runtime } = makeRuntime();
    runtime.setTheme({ colorScheme: "light" });
    const received: Theme[] = [];
    void runtime.custom((_surface, theme, _done) => {
      received.push(theme);
      return {};
    });
    expect(received[0]).toEqual({ colorScheme: "light" });
  });
});
