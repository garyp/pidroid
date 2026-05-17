import { describe, expect, it, vi } from "vitest";
import {
  handleGateToolCall,
  handlePlatformApproval,
} from "../src/ui/extension-ui-handlers";

describe("handlePlatformApproval", () => {
  it("calls approval_grant with the token from params (not the decision)", async () => {
    const invokeFn = vi.fn(async () => undefined);
    const result = await handlePlatformApproval(
      { token: "tok-real", action: "write_settings", target: "settings.json", description: "x" },
      "session",
      invokeFn as any,
    );
    expect(invokeFn).toHaveBeenCalledWith("approval_grant", { token: "tok-real", lifetime: "session" });
    expect(result).toEqual({ ok: true, value: { token: "tok-real", lifetime: "session" } });
  });

  it("returns deny without calling approval_grant", async () => {
    const invokeFn = vi.fn(async () => undefined);
    const result = await handlePlatformApproval(
      { token: "tok-real", action: "write_settings", target: "settings.json", description: "x" },
      "deny",
      invokeFn as any,
    );
    expect(invokeFn).not.toHaveBeenCalled();
    expect(result).toEqual({ ok: false, error: "user denied approval" });
  });

  it("returns error when approval_grant rejects", async () => {
    const invokeFn = vi.fn(async () => { throw new Error("unknown approval token: tok-real"); });
    const result = await handlePlatformApproval(
      { token: "tok-real", action: "write_settings", target: "settings.json", description: "x" },
      "once",
      invokeFn as any,
    );
    expect(result.ok).toBe(false);
    expect((result as any).error).toContain("unknown approval token");
  });
});

describe("handleGateToolCall", () => {
  it("does NOT call approval_grant for any decision", () => {
    const invokeSpy = vi.fn();
    vi.doMock("@tauri-apps/api/core", () => ({ invoke: invokeSpy }));
    for (const d of ["once", "session", "project", "deny"] as const) {
      handleGateToolCall(
        { tool: "write", target: "/work/foo.ts", description: "Approve write?" },
        d,
      );
    }
    expect(invokeSpy).not.toHaveBeenCalled();
    vi.doUnmock("@tauri-apps/api/core");
  });

  it("maps sheet decisions to gate decision triad", () => {
    const params = { tool: "write", target: "/work/foo.ts", description: "x" };
    expect(handleGateToolCall(params, "once")).toEqual({ ok: true, value: { decision: "allow_once" } });
    expect(handleGateToolCall(params, "session")).toEqual({ ok: true, value: { decision: "allow_session" } });
    expect(handleGateToolCall(params, "project")).toEqual({ ok: true, value: { decision: "allow_session" } });
    expect(handleGateToolCall(params, "deny")).toEqual({ ok: true, value: { decision: "deny" } });
  });
});
