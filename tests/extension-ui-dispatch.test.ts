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

describe("extension_ui_request dispatch", () => {
  it("server emits a request and resolves when client responds", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(makeFakeSession());
    const server = createPiRpcServer({ port: port2, runtime });
    const client = new PiRpcClient(port1 as any);

    client.setExtensionUIHandler(async (method, params) => {
      expect(method).toBe("request_platform_approval");
      expect((params as any).action).toBe("write_extensions");
      return { ok: true, value: { token: (params as any).token, lifetime: "session" } };
    });

    const result = await withApproval(
      (() => {
        let calls = 0;
        return async () => {
          calls++;
          if (calls === 1) throw new Error("NeedsApproval:tok-xyz:write_extensions:extensions/foo.ts");
          return "wrote-file";
        };
      })(),
      (method, params) => server.requestUI(method, params) as Promise<any>,
    );

    expect(result).toBe("wrote-file");

    server.dispose();
  });

  it("client without a handler still surfaces request events to subscribers", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(makeFakeSession());
    const server = createPiRpcServer({ port: port2, runtime });
    const client = new PiRpcClient(port1 as any);
    const seen: any[] = [];
    client.subscribe((e) => seen.push(e));

    server.requestUI("request_platform_approval", {
      token: "tok-no-handler",
      action: "write_extensions",
      target: "extensions/x.ts",
      description: "test",
    });

    await new Promise((r) => setTimeout(r, 30));
    const reqEvent = seen.find((e) => e.type === "extension_ui_request");
    expect(reqEvent).toBeDefined();
    expect(reqEvent.method).toBe("request_platform_approval");

    server.dispose();
  });
});
