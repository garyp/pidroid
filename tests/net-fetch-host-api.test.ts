import { describe, it, expect, vi } from "vitest";
import { createNetHostApi } from "../src/agent/js-engine/net-host-api";
import { decodeBinaryEnvelope, encodeBinaryEnvelope } from "../src/lib/binary-envelope";
import type { JsFetchOpenMeta, JsFetchResponseMeta } from "../src/agent/js-engine/types";

const OK_META: JsFetchResponseMeta = {
  status: 200, statusText: "OK", url: "https://x.test/",
  headers: [], truncated: false, responseType: "basic",
};
const OK_BODY = new TextEncoder().encode("hi");
const OK_ENVELOPE = encodeBinaryEnvelope(OK_META, OK_BODY).buffer;

const OK_OPEN_META: JsFetchOpenMeta = {
  streamId: 1, status: 200, statusText: "OK", url: "https://x.test/",
  redirected: false, responseType: "basic", headers: [],
};
const OK_OPEN_ENVELOPE = encodeBinaryEnvelope(OK_OPEN_META, new Uint8Array(0)).buffer;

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

  // Task 2 (Phase 2C streaming): fetchOpen/fetchRead/fetchAbort ride the same
  // binary-envelope + invoke pattern as `fetch` above, over three new Rust
  // commands (net_fetch_open/read/abort). The single most important
  // correctness point: fetchOpen is approval-wrapped (it's the first hop and
  // can surface NeedsApproval), fetchRead/fetchAbort must NOT be — approval
  // already happened at open, and re-wrapping would re-prompt per read.
  describe("fetchOpen", () => {
    it("sends the request as a binary envelope to net_fetch_open and decodes the (no-payload) open meta", async () => {
      const invoke = vi.fn().mockResolvedValue(OK_OPEN_ENVELOPE);
      const withApproval = async <T>(fn: () => Promise<T>) => fn();
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      const res = await host.fetchOpen({ url: "https://x.test/", headers: [], hasBody: false });
      expect(res).toEqual(OK_OPEN_META);

      expect(invoke).toHaveBeenCalledTimes(1);
      const [cmd, envelopeArg] = invoke.mock.calls[0]!;
      expect(cmd).toBe("net_fetch_open");
      const { meta, payload } = decodeBinaryEnvelope(envelopeArg as Uint8Array);
      expect(meta).toEqual({ url: "https://x.test/", headers: [], hasBody: false });
      expect(payload.length).toBe(0);
    });

    it("carries the request body buffer byte-exact", async () => {
      const invoke = vi.fn().mockResolvedValue(OK_OPEN_ENVELOPE);
      const withApproval = async <T>(fn: () => Promise<T>) => fn();
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      const body = new Uint8Array([7, 0, 250]);
      await host.fetchOpen({ url: "https://x.test/", headers: [], hasBody: true }, body);
      const [, envelopeArg] = invoke.mock.calls[0]!;
      const { payload } = decodeBinaryEnvelope(envelopeArg as Uint8Array);
      expect(Array.from(payload)).toEqual([7, 0, 250]);
    });

    it("retries via withApproval on NeedsApproval, same as fetch", async () => {
      const invoke = vi
        .fn()
        .mockRejectedValueOnce(new Error("NeedsApproval:tok:network_fetch:https://x.test"))
        .mockResolvedValueOnce(OK_OPEN_ENVELOPE);
      const requestUI = vi.fn().mockResolvedValue({ token: "tok", lifetime: "session" });
      const { withApproval } = await import("../src/agent/pi-rpc-server");
      const host = createNetHostApi({ invoke: invoke as never, requestUI: requestUI as never, withApproval });
      const res = await host.fetchOpen({ url: "https://x.test/", headers: [], hasBody: false });
      expect(res).toEqual(OK_OPEN_META);
      expect(requestUI).toHaveBeenCalledTimes(1);
      expect(invoke).toHaveBeenCalledTimes(2);
    });
  });

  describe("fetchRead", () => {
    it("sends {streamId, maxBytes} to net_fetch_read and returns {chunk, done} byte-exact, WITHOUT approval wrapping", async () => {
      const readMeta = { done: false };
      const chunk = new Uint8Array([1, 2, 3]);
      const invoke = vi.fn().mockResolvedValue(encodeBinaryEnvelope(readMeta, chunk).buffer);
      // A withApproval that throws if invoked — proves fetchRead bypasses it entirely.
      const withApproval = vi.fn(async () => {
        throw new Error("fetchRead must not go through withApproval");
      });
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      const res = await host.fetchRead(9, 64);
      expect(res.done).toBe(false);
      expect(Array.from(res.chunk)).toEqual([1, 2, 3]);
      expect(withApproval).not.toHaveBeenCalled();

      const [cmd, envelopeArg] = invoke.mock.calls[0]!;
      expect(cmd).toBe("net_fetch_read");
      const { meta, payload } = decodeBinaryEnvelope(envelopeArg as Uint8Array);
      expect(meta).toEqual({ streamId: 9, maxBytes: 64 });
      expect(payload.length).toBe(0); // request body is always empty for a read
    });

    it("reports done:true with an empty chunk at EOF", async () => {
      const invoke = vi.fn().mockResolvedValue(encodeBinaryEnvelope({ done: true }, new Uint8Array(0)).buffer);
      const withApproval = async <T>(fn: () => Promise<T>) => fn();
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      const res = await host.fetchRead(9);
      expect(res.done).toBe(true);
      expect(res.chunk.length).toBe(0);
    });
  });

  describe("fetchAbort", () => {
    it("sends {streamId} to net_fetch_abort, WITHOUT approval wrapping, and resolves void", async () => {
      const invoke = vi.fn().mockResolvedValue(undefined); // net_fetch_abort returns Result<(), String> -> null, not an envelope
      const withApproval = vi.fn(async () => {
        throw new Error("fetchAbort must not go through withApproval");
      });
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      await expect(host.fetchAbort(9)).resolves.toBeUndefined();
      expect(withApproval).not.toHaveBeenCalled();

      const [cmd, envelopeArg] = invoke.mock.calls[0]!;
      expect(cmd).toBe("net_fetch_abort");
      const { meta, payload } = decodeBinaryEnvelope(envelopeArg as Uint8Array);
      expect(meta).toEqual({ streamId: 9 });
      expect(payload.length).toBe(0);
    });
  });
});
