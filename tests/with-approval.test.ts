import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (_cmd: string, _args: any) => undefined),
}));

import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { createMockStreamFn } from "../src/agent/mock-llm";
import { createPiRpcServer, withApproval } from "../src/agent/pi-rpc-server";
import { PiRpcClient } from "../src/pi-rpc/client";

describe("withApproval end-to-end", () => {
  it("retries the action after the user approves", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, streamFn: createMockStreamFn() });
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
});
