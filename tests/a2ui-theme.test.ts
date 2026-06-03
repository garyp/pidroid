import { describe, it, expect } from "vitest";
import type { PiRpcCommand } from "../src/pi-rpc/types";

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
