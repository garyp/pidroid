import { describe, it, expect, vi } from "vitest";
import { createNetHostApi } from "../src/agent/js-engine/net-host-api";
import type { JsFetchResponse } from "../src/agent/js-engine/types";

const OK: JsFetchResponse = {
  status: 200, statusText: "OK", url: "https://x.test/",
  headers: [], bodyBase64: "", truncated: false,
};

describe("createNetHostApi", () => {
  it("passes { req } to net_fetch and returns the response", async () => {
    const invoke = vi.fn().mockResolvedValue(OK);
    const requestUI = vi.fn();
    // Pass-through withApproval (no NeedsApproval thrown).
    const withApproval = async <T>(fn: () => Promise<T>) => fn();
    const host = createNetHostApi({ invoke: invoke as never, requestUI: requestUI as never, withApproval });
    const res = await host.fetch({ url: "https://x.test/", headers: [] });
    expect(res).toEqual(OK);
    expect(invoke).toHaveBeenCalledWith("net_fetch", { req: { url: "https://x.test/", headers: [] } });
  });

  it("retries via withApproval on NeedsApproval", async () => {
    const invoke = vi
      .fn()
      .mockRejectedValueOnce(new Error("NeedsApproval:tok:network_fetch:https://x.test"))
      .mockResolvedValueOnce(OK);
    const requestUI = vi.fn().mockResolvedValue({ token: "tok", lifetime: "session" });
    // Use the real withApproval to prove the wiring.
    const { withApproval } = await import("../src/agent/pi-rpc-server");
    const host = createNetHostApi({ invoke: invoke as never, requestUI: requestUI as never, withApproval });
    const res = await host.fetch({ url: "https://x.test/", headers: [] });
    expect(res).toEqual(OK);
    expect(requestUI).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledTimes(2);
  });
});
