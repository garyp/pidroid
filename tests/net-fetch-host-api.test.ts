import { describe, it, expect, vi } from "vitest";
import { createNetHostApi } from "../src/agent/js-engine/net-host-api";
import { decodeBinaryEnvelope, encodeBinaryEnvelope } from "../src/lib/binary-envelope";
import type { JsFetchResponseMeta } from "../src/agent/js-engine/types";

const OK_META: JsFetchResponseMeta = {
  status: 200, statusText: "OK", url: "https://x.test/",
  headers: [], truncated: false,
};
const OK_BODY = new TextEncoder().encode("hi");
const OK_ENVELOPE = encodeBinaryEnvelope(OK_META, OK_BODY).buffer;

describe("createNetHostApi", () => {
  it("sends the request as a binary envelope and decodes the response envelope", async () => {
    const invoke = vi.fn().mockResolvedValue(OK_ENVELOPE);
    const requestUI = vi.fn();
    // Pass-through withApproval (no NeedsApproval thrown).
    const withApproval = async <T>(fn: () => Promise<T>) => fn();
    const host = createNetHostApi({ invoke: invoke as never, requestUI: requestUI as never, withApproval });
    const res = await host.fetch({ url: "https://x.test/", headers: [], hasBody: false });
    expect(res.meta).toEqual(OK_META);
    expect(Array.from(res.body)).toEqual(Array.from(OK_BODY));

    expect(invoke).toHaveBeenCalledTimes(1);
    const [cmd, envelopeArg] = invoke.mock.calls[0]!;
    expect(cmd).toBe("net_fetch");
    const { meta, payload } = decodeBinaryEnvelope(envelopeArg as Uint8Array);
    expect(meta).toEqual({ url: "https://x.test/", headers: [], hasBody: false });
    expect(payload.length).toBe(0); // no request body supplied
  });

  it("carries the request body buffer inside the envelope, byte-exact", async () => {
    const invoke = vi.fn().mockResolvedValue(OK_ENVELOPE);
    const withApproval = async <T>(fn: () => Promise<T>) => fn();
    const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
    const body = new Uint8Array([7, 0, 250]);
    await host.fetch({ url: "https://x.test/", headers: [], hasBody: true }, body);

    const [, envelopeArg] = invoke.mock.calls[0]!;
    const { payload } = decodeBinaryEnvelope(envelopeArg as Uint8Array);
    expect(Array.from(payload)).toEqual([7, 0, 250]);
  });

  it("retries via withApproval on NeedsApproval", async () => {
    const invoke = vi
      .fn()
      .mockRejectedValueOnce(new Error("NeedsApproval:tok:network_fetch:https://x.test"))
      .mockResolvedValueOnce(OK_ENVELOPE);
    const requestUI = vi.fn().mockResolvedValue({ token: "tok", lifetime: "session" });
    // Use the real withApproval to prove the wiring.
    const { withApproval } = await import("../src/agent/pi-rpc-server");
    const host = createNetHostApi({ invoke: invoke as never, requestUI: requestUI as never, withApproval });
    const res = await host.fetch({ url: "https://x.test/", headers: [], hasBody: false });
    expect(res.meta).toEqual(OK_META);
    expect(requestUI).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledTimes(2);
  });
});
