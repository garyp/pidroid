import { describe, expect, it } from "vitest";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { createMockStreamFn } from "../src/agent/mock-llm";
import { createPiRpcServer, withApproval } from "../src/agent/pi-rpc-server";
import { PiRpcClient } from "../src/pi-rpc/client";

describe("extension_ui_request dispatch", () => {
  it("server emits a request and resolves when client responds", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2, streamFn: createMockStreamFn() });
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
    const server = createPiRpcServer({ port: port2, streamFn: createMockStreamFn() });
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
