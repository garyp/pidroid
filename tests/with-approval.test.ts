import { describe, expect, it, vi } from "vitest";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { createPiRpcServer, withApproval } from "../src/agent/pi-rpc-server";
import { PiRpcClient } from "../src/pi-rpc/client";

function makeFakeSession(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    messages: [],
    sessionManager: { getLeafId: vi.fn().mockReturnValue("leaf-1"), getSessionDir: vi.fn().mockReturnValue("/sessions") },
    subscribe: vi.fn().mockReturnValue(() => {}),
    prompt: vi.fn().mockResolvedValue(undefined),
    abort: vi.fn().mockResolvedValue(undefined),
    setModel: vi.fn().mockResolvedValue(undefined),
    setSessionName: vi.fn(),
    compact: vi.fn().mockResolvedValue({}),
    setAutoCompactionEnabled: vi.fn(),
    steer: vi.fn().mockResolvedValue(undefined),
    followUp: vi.fn().mockResolvedValue(undefined),
    clearQueue: vi.fn(),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn().mockResolvedValue(undefined),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({}),
    exportToJsonl: vi.fn(),
    exportToHtml: vi.fn().mockResolvedValue(""),
    modelRegistry: { getAvailable: vi.fn().mockReturnValue([]) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
    ...overrides,
  } as any;
}

function makeFakeRuntime(session: ReturnType<typeof makeFakeSession>) {
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

describe("withApproval end-to-end", () => {
  it("retries the action after the user approves", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(makeFakeSession());
    const server = createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);
    client.setExtensionUIHandler(async (_method, params) => ({
      ok: true,
      value: { token: (params as any).token, lifetime: "once" },
    }));

    let calls = 0;
    const action = async () => {
      calls++;
      if (calls === 1) throw new Error("NeedsApproval:t1:write_settings:settings.json");
      return "ok";
    };
    const result = await withApproval(
      action,
      (m, p) => server.requestUI(m, p) as any,
    );
    expect(result).toBe("ok");
    expect(calls).toBe(2);
    server.dispose();
  });

  it("threads capabilities into the approval request params", async () => {
    let calls = 0;
    const requestUI = vi.fn().mockResolvedValue({ token: "t", lifetime: "once" });
    const fn = vi.fn(async () => {
      if (calls++ === 0) throw new Error("NeedsApproval:t:write_extensions:resources/extensions/foo.js");
      return "ok";
    });
    const out = await withApproval(fn, requestUI, ["ui", "network"]);
    expect(out).toBe("ok");
    expect(requestUI).toHaveBeenCalledWith("request_platform_approval", expect.objectContaining({
      action: "write_extensions", target: "resources/extensions/foo.js", capabilities: ["ui", "network"],
    }));
  });
});
