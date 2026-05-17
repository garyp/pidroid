import { describe, expect, it, vi } from "vitest";
import { permissionGate } from "../src/extensions-default/permission-gate";

describe("permission-gate extension", () => {
  it("passes through read/grep/find/ls calls", async () => {
    const ui = { confirm: vi.fn() };
    for (const name of ["read", "grep", "find", "ls"]) {
      const result = await permissionGate({ toolName: name, input: {} }, { ui } as any);
      expect(result).toBeUndefined();
    }
    expect(ui.confirm).not.toHaveBeenCalled();
  });

  it("prompts the user for write tool calls", async () => {
    const ui = { confirm: vi.fn().mockResolvedValue("session") };
    const result = await permissionGate(
      { toolName: "write", input: { path: "/work/foo.ts" } },
      { ui, sessionAllowed: new Set() } as any,
    );
    expect(ui.confirm).toHaveBeenCalled();
    expect(result).toBeUndefined();
  });

  it("blocks when the user denies", async () => {
    const ui = { confirm: vi.fn().mockResolvedValue("deny") };
    const result = await permissionGate(
      { toolName: "edit", input: { path: "/work/foo.ts" } },
      { ui, sessionAllowed: new Set() } as any,
    );
    expect(result).toEqual({ block: true, reason: expect.stringContaining("denied") });
  });

  it("skips prompting on subsequent calls when 'session' was chosen", async () => {
    const sessionAllowed = new Set<string>();
    const ui = { confirm: vi.fn().mockResolvedValue("session") };

    await permissionGate(
      { toolName: "write", input: { path: "/work/foo.ts" } },
      { ui, sessionAllowed } as any,
    );
    await permissionGate(
      { toolName: "write", input: { path: "/work/bar.ts" } },
      { ui, sessionAllowed } as any,
    );
    expect(ui.confirm).toHaveBeenCalledTimes(1);
  });
});
