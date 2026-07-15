import { describe, expect, it, vi, beforeEach } from "vitest";

// permissionGate is the only side-effectful dependency of gate-tool-def.ts.
vi.mock("../src/extensions-default", () => ({
  permissionGate: vi.fn(),
}));

import { gateToolDef } from "../src/agent/gate-tool-def";
import { permissionGate } from "../src/extensions-default";

const mockPermissionGate = permissionGate as ReturnType<typeof vi.fn>;

function makeWriteTool() {
  const execute = vi.fn().mockResolvedValue({
    content: [{ type: "text", text: "wrote file" }],
    details: null,
  });
  return {
    name: "write",
    label: "Write",
    description: "Write a file",
    parameters: {},
    execute,
  } as any;
}

function makeCtx() {
  return {
    ui: { confirm: vi.fn() },
    sessionAllowed: new Set<string>(),
  };
}

describe("gateToolDef", () => {
  beforeEach(() => {
    mockPermissionGate.mockReset();
  });

  it("passes through tools that are not write or edit", () => {
    const tool = { name: "read", execute: vi.fn() } as any;
    const gated = gateToolDef(tool, makeCtx());
    expect(gated).toBe(tool); // exact same reference — no wrapping
  });

  it("wraps write tools and calls permissionGate on execute", async () => {
    mockPermissionGate.mockResolvedValue(undefined); // not blocked
    const tool = makeWriteTool();
    const ctx = makeCtx();
    const gated = gateToolDef(tool, ctx);
    await gated.execute("call-1", { path: "/work/foo.ts", content: "x" }, undefined, undefined, {} as any);
    expect(mockPermissionGate).toHaveBeenCalledWith(
      { toolName: "write", input: { path: "/work/foo.ts", content: "x" } },
      ctx,
    );
    expect(tool.execute).toHaveBeenCalledOnce();
  });

  it("throws when permissionGate returns block:true (so agent loop sets isError:true)", async () => {
    mockPermissionGate.mockResolvedValue({ block: true, reason: "User denied write to /work/foo.ts" });
    const tool = makeWriteTool();
    const gated = gateToolDef(tool, makeCtx());
    await expect(
      gated.execute("call-2", { path: "/work/foo.ts", content: "x" }, undefined, undefined, {} as any),
    ).rejects.toThrow("User denied write to /work/foo.ts");
    expect(tool.execute).not.toHaveBeenCalled();
  });

  it("still calls the underlying execute when not blocked", async () => {
    mockPermissionGate.mockResolvedValue(undefined);
    const tool = makeWriteTool();
    const gated = gateToolDef(tool, makeCtx());
    const result = await gated.execute("call-3", { path: "/work/bar.ts", content: "y" }, undefined, undefined, {} as any);
    expect(tool.execute).toHaveBeenCalledWith("call-3", { path: "/work/bar.ts", content: "y" }, undefined, undefined, expect.anything());
    expect(result).toEqual({ content: [{ type: "text", text: "wrote file" }], details: null });
  });

  it("wraps javascript tool calls identically to write/edit", async () => {
    mockPermissionGate.mockResolvedValue({ block: true, reason: "denied javascript" });
    const jsTool = { name: "javascript", label: "javascript", description: "", parameters: {}, execute: vi.fn() } as any;
    const gated = gateToolDef(jsTool, makeCtx());
    await expect(
      gated.execute("call-5", { code: "return 1;" }, undefined, undefined, {} as any),
    ).rejects.toThrow("denied javascript");
    expect(jsTool.execute).not.toHaveBeenCalled();
  });

  it("wraps edit tools identically", async () => {
    mockPermissionGate.mockResolvedValue({ block: true, reason: "denied edit" });
    const editTool = { name: "edit", label: "Edit", description: "", parameters: {}, execute: vi.fn() } as any;
    const gated = gateToolDef(editTool, makeCtx());
    await expect(
      gated.execute("call-4", { path: "/work/foo.ts" }, undefined, undefined, {} as any),
    ).rejects.toThrow("denied edit");
    expect(editTool.execute).not.toHaveBeenCalled();
  });
});
