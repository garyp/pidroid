import { describe, expect, it, vi } from "vitest";
import { permissionGateFactory, type GateConfirmRequest } from "../src/extensions-default/permission-gate";

type Decision = "once" | "session" | "deny";
type ToolCallEvent = { toolName: string; input: Record<string, unknown> };
type ToolCallHandler = (event: ToolCallEvent) => Promise<{ block: true; reason: string } | undefined>;

/**
 * Instantiates the extension with a mock `gateConfirm` and captures the
 * `tool_call` handler it registers, so tests drive the gate one layer out from
 * the (now internal) decision logic — the same way the runtime would.
 */
function setup(gateConfirm: (req: GateConfirmRequest) => Promise<Decision> = vi.fn(async () => "once")) {
  let handler: ToolCallHandler | undefined;
  const pi = {
    on: vi.fn((event: string, h: ToolCallHandler) => {
      if (event === "tool_call") handler = h;
    }),
  };
  permissionGateFactory({ gateConfirm })(pi as never);
  if (!handler) throw new Error("factory did not register a tool_call handler");
  return { handler, gateConfirm, on: pi.on };
}

describe("permission-gate extension", () => {
  it("registers exactly one tool_call handler", () => {
    const { on } = setup();
    expect(on).toHaveBeenCalledWith("tool_call", expect.any(Function));
    expect(on).toHaveBeenCalledTimes(1);
  });

  it("passes through read/grep/find/ls calls without prompting", async () => {
    const gateConfirm = vi.fn(async () => "once" as Decision);
    const { handler } = setup(gateConfirm);
    for (const name of ["read", "grep", "find", "ls"]) {
      expect(await handler({ toolName: name, input: {} })).toBeUndefined();
    }
    expect(gateConfirm).not.toHaveBeenCalled();
  });

  it("prompts the user for write tool calls", async () => {
    const gateConfirm = vi.fn(async () => "session" as Decision);
    const { handler } = setup(gateConfirm);
    const result = await handler({ toolName: "write", input: { path: "/work/foo.ts" } });
    expect(gateConfirm).toHaveBeenCalledWith({ tool: "write", target: "/work/foo.ts" });
    expect(result).toBeUndefined();
  });

  it("blocks when the user denies", async () => {
    const gateConfirm = vi.fn(async () => "deny" as Decision);
    const { handler } = setup(gateConfirm);
    const result = await handler({ toolName: "edit", input: { path: "/work/foo.ts" } });
    expect(result).toEqual({ block: true, reason: expect.stringContaining("denied") });
  });

  it("skips prompting on subsequent calls when 'session' was chosen", async () => {
    const gateConfirm = vi.fn(async () => "session" as Decision);
    const { handler } = setup(gateConfirm);
    await handler({ toolName: "write", input: { path: "/work/foo.ts" } });
    await handler({ toolName: "write", input: { path: "/work/bar.ts" } });
    expect(gateConfirm).toHaveBeenCalledTimes(1);
  });

  it("scopes an 'allow for session' grant to the AgentSession — a fresh instance re-prompts", async () => {
    // A new factory instance is what loadExtensionsAsync builds on every session
    // rebuild (/clear, switch, fork). Its sessionAllowed starts empty, so the
    // grant does NOT carry over — the pi-idiomatic per-session scope.
    const gateConfirm = vi.fn(async () => "session" as Decision);
    const a = setup(gateConfirm);
    await a.handler({ toolName: "write", input: { path: "/work/foo.ts" } });
    const b = setup(gateConfirm);
    await b.handler({ toolName: "write", input: { path: "/work/foo.ts" } });
    expect(gateConfirm).toHaveBeenCalledTimes(2);
  });

  it("prompts for javascript and passes the full program through untruncated", async () => {
    const gateConfirm = vi.fn(async (_req: GateConfirmRequest) => "once" as Decision);
    const { handler } = setup(gateConfirm);
    const code = "await fs.writeFile('/etc/passwd', 'x');" + "x".repeat(2000);
    const result = await handler({ toolName: "javascript", input: { code } });
    expect(result).toBeUndefined();
    const [request] = gateConfirm.mock.calls[0] as [GateConfirmRequest];
    expect(request.tool).toBe("javascript");
    expect(request.target).toBe(code);
    expect(request.target).not.toContain("truncated");
  });

  it("blocks javascript when the user denies", async () => {
    const gateConfirm = vi.fn(async () => "deny" as Decision);
    const { handler } = setup(gateConfirm);
    const result = await handler({ toolName: "javascript", input: { code: "fs.rm('/')" } });
    expect(result).toEqual({ block: true, reason: expect.stringContaining("denied") });
  });

  it("falls back to a generic target when the tool call has no path/file_path/command", async () => {
    const gateConfirm = vi.fn(async (_req: GateConfirmRequest) => "once" as Decision);
    const { handler } = setup(gateConfirm);
    await handler({ toolName: "write", input: {} });
    const [request] = gateConfirm.mock.calls[0] as [GateConfirmRequest];
    expect(request.target).toBe("(no target)");
  });
});
