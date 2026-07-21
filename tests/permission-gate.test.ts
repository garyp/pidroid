import { describe, expect, it, vi } from "vitest";
import { parseConfirmTitle, permissionGate } from "../src/extensions-default/permission-gate";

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

  it("prompts the user for javascript tool calls (javascript-tool-phase-1)", async () => {
    const ui = { confirm: vi.fn().mockResolvedValue("once") };
    const result = await permissionGate(
      { toolName: "javascript", input: { code: "return 1;" } },
      { ui, sessionAllowed: new Set() } as any,
    );
    expect(ui.confirm).toHaveBeenCalled();
    expect(result).toBeUndefined();
  });

  it("blocks javascript when the user denies (javascript-tool-phase-1)", async () => {
    const ui = { confirm: vi.fn().mockResolvedValue("deny") };
    const result = await permissionGate(
      { toolName: "javascript", input: { code: "fs.writeFile('/etc/passwd', 'x')" } },
      { ui, sessionAllowed: new Set() } as any,
    );
    expect(result).toEqual({ block: true, reason: expect.stringContaining("denied") });
  });

  it("shows the code being executed in the javascript approval prompt", async () => {
    const ui = { confirm: vi.fn().mockResolvedValue("once") };
    await permissionGate(
      { toolName: "javascript", input: { code: "await fs.writeFile('/etc/passwd', 'x');" } },
      { ui, sessionAllowed: new Set() } as any,
    );
    const [title] = ui.confirm.mock.calls[0] as [string, unknown];
    expect(title).toContain("await fs.writeFile('/etc/passwd', 'x');");
    expect(title).not.toContain("(no target)");
  });

  it("passes the full javascript program through to the approval prompt without truncation", async () => {
    const ui = { confirm: vi.fn().mockResolvedValue("once") };
    const code = "x".repeat(2000);
    await permissionGate(
      { toolName: "javascript", input: { code } },
      { ui, sessionAllowed: new Set() } as any,
    );
    const [title] = ui.confirm.mock.calls[0] as [string, unknown];
    expect(title).toContain(code);
    expect(title).not.toContain("truncated");
  });
});

describe("parseConfirmTitle", () => {
  it("keeps the description to just the question line, not the target", () => {
    const code = "const string = \"hello world\";\nconsole.log(string);";
    const { tool, target, description } = parseConfirmTitle(`Allow javascript?\n\n${code}`);
    expect(tool).toBe("javascript");
    expect(target).toBe(code);
    expect(description).toBe("Allow javascript?");
    expect(description).not.toContain(code);
  });

  it("extracts a short path target for write/edit the same way", () => {
    const { tool, target, description } = parseConfirmTitle("Allow write?\n\n/work/foo.ts");
    expect(tool).toBe("write");
    expect(target).toBe("/work/foo.ts");
    expect(description).toBe("Allow write?");
  });

  it("falls back to a generic target when none was provided", () => {
    const { target } = parseConfirmTitle("Allow read?");
    expect(target).toBe("tool call");
  });
});
