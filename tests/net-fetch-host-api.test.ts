import { describe, it, expect, vi } from "vitest";
import { createNetHostApi, WEB_FETCH_BUFFER_CAP_BYTES } from "../src/agent/js-engine/net-host-api";
import { decodeBinaryEnvelope, encodeBinaryEnvelope } from "../src/lib/binary-envelope";
import type { JsFetchOpenMeta } from "../src/agent/js-engine/types";

const OK_OPEN_META: JsFetchOpenMeta = {
  streamId: 1, status: 200, statusText: "OK", url: "https://x.test/",
  redirected: false, responseType: "basic", headers: [],
};
const OK_OPEN_ENVELOPE = encodeBinaryEnvelope(OK_OPEN_META, new Uint8Array(0)).buffer;

const utf8 = (s: string) => new TextEncoder().encode(s);
const openEnvelope = (over: Partial<JsFetchOpenMeta> = {}) =>
  encodeBinaryEnvelope({ ...OK_OPEN_META, ...over }, new Uint8Array(0)).buffer;
const readEnvelope = (chunk: Uint8Array, done: boolean) =>
  encodeBinaryEnvelope({ done }, chunk).buffer;

describe("createNetHostApi", () => {
  // Task 2 (Phase 2C streaming): fetchOpen/fetchRead/fetchAbort ride the same
  // binary-envelope + invoke pattern, over three Rust commands
  // (net_fetch_open/read/abort). The single most important correctness point:
  // fetchOpen is approval-wrapped (it's the first hop and can surface
  // NeedsApproval), fetchRead/fetchAbort must NOT be — approval already
  // happened at open, and re-wrapping would re-prompt per read.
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

    it("retries via withApproval on NeedsApproval", async () => {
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

  // fetchBuffered — the agent-worker helper the `web_fetch` extension uses. It
  // drains the streaming path (open -> read* -> EOF|cap) behind a SINGLE
  // withApproval around the open, returning the old buffered `JsFetchResult`
  // shape ({meta,body}) so web-fetch.ts needs no change. Approval fires once
  // (at open); reads/aborts are never re-gated.
  describe("fetchBuffered", () => {
    it("drains multiple read chunks to EOF and returns the concatenated body, truncated:false", async () => {
      const reads = [
        readEnvelope(utf8("hello "), false),
        readEnvelope(utf8("world"), false),
        readEnvelope(new Uint8Array(0), true),
      ];
      const invoke = vi.fn(async (cmd: string) => {
        if (cmd === "net_fetch_open") return openEnvelope();
        if (cmd === "net_fetch_read") return reads.shift();
        if (cmd === "net_fetch_abort") return undefined;
        throw new Error("unexpected command " + cmd);
      });
      const withApproval = async <T>(fn: () => Promise<T>) => fn();
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      const res = await host.fetchBuffered({ url: "https://x.test/", headers: [], hasBody: false });

      expect(new TextDecoder().decode(res.body)).toBe("hello world");
      expect(res.meta.truncated).toBe(false);
      expect(res.meta.status).toBe(200);
      expect(res.meta.url).toBe("https://x.test/");
      expect(res.meta.responseType).toBe("basic");
      // A natural EOF must NOT abort (Rust evicts the stream on EOF already).
      const cmds = invoke.mock.calls.map((c) => c[0]);
      expect(cmds).not.toContain("net_fetch_abort");
    });

    it("a body of EXACTLY the cap that then EOFs is NOT truncated and does not abort (off-by-one)", async () => {
      // Single read returns exactly WEB_FETCH_BUFFER_CAP_BYTES bytes AND
      // reports done:true in the same read — the exact boundary case the old
      // `total >= cap` check mishandled (it fired before the `done` check
      // ever ran, aborting a stream that had already reached EOF cleanly).
      const exact = new Uint8Array(WEB_FETCH_BUFFER_CAP_BYTES).fill(0x41);
      const invoke = vi.fn(async (cmd: string) => {
        if (cmd === "net_fetch_open") return openEnvelope();
        if (cmd === "net_fetch_read") return readEnvelope(exact, true);
        throw new Error("unexpected command " + cmd);
      });
      const withApproval = async <T>(fn: () => Promise<T>) => fn();
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      const res = await host.fetchBuffered({ url: "https://x.test/", headers: [], hasBody: false });

      expect(res.meta.truncated).toBe(false);
      expect(res.body.length).toBe(WEB_FETCH_BUFFER_CAP_BYTES);
      const cmds = invoke.mock.calls.map((c) => c[0]);
      expect(cmds).not.toContain("net_fetch_abort");
    });

    it("stops at the cap, aborts the stream, and reports truncated:true (body clamped to the cap)", async () => {
      // One oversized chunk exceeds the cap on the first read.
      const big = new Uint8Array(WEB_FETCH_BUFFER_CAP_BYTES + 100).fill(0x41);
      let aborted = false;
      const invoke = vi.fn(async (cmd: string) => {
        if (cmd === "net_fetch_open") return openEnvelope();
        if (cmd === "net_fetch_read") return readEnvelope(big, false);
        if (cmd === "net_fetch_abort") { aborted = true; return undefined; }
        throw new Error("unexpected command " + cmd);
      });
      const withApproval = async <T>(fn: () => Promise<T>) => fn();
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      const res = await host.fetchBuffered({ url: "https://x.test/", headers: [], hasBody: false });

      expect(res.meta.truncated).toBe(true);
      expect(res.body.length).toBe(WEB_FETCH_BUFFER_CAP_BYTES);
      expect(aborted).toBe(true);
    });

    it("wraps the open in a single withApproval and replays the whole drain on NeedsApproval", async () => {
      const reads = [readEnvelope(utf8("ok"), false), readEnvelope(new Uint8Array(0), true)];
      let openCalls = 0;
      const invoke = vi.fn(async (cmd: string) => {
        if (cmd === "net_fetch_open") {
          openCalls++;
          if (openCalls === 1) throw new Error("NeedsApproval:tok:network_fetch:https://x.test");
          return openEnvelope();
        }
        if (cmd === "net_fetch_read") return reads.shift();
        throw new Error("unexpected command " + cmd);
      });
      const requestUI = vi.fn().mockResolvedValue({ token: "tok", lifetime: "session" });
      const { withApproval } = await import("../src/agent/pi-rpc-server");
      const host = createNetHostApi({ invoke: invoke as never, requestUI: requestUI as never, withApproval });
      const res = await host.fetchBuffered({ url: "https://x.test/", headers: [], hasBody: false });

      expect(new TextDecoder().decode(res.body)).toBe("ok");
      // Approval prompted exactly once; the open was retried after the grant.
      expect(requestUI).toHaveBeenCalledTimes(1);
      expect(openCalls).toBe(2);
    });

    it("carries the request body buffer into net_fetch_open byte-exact", async () => {
      const reads = [readEnvelope(new Uint8Array(0), true)];
      const invoke = vi.fn(async (cmd: string, _arg?: unknown) => {
        if (cmd === "net_fetch_open") return openEnvelope();
        if (cmd === "net_fetch_read") return reads.shift();
        throw new Error("unexpected command " + cmd);
      });
      const withApproval = async <T>(fn: () => Promise<T>) => fn();
      const host = createNetHostApi({ invoke: invoke as never, requestUI: vi.fn() as never, withApproval });
      const body = new Uint8Array([9, 8, 7]);
      await host.fetchBuffered({ url: "https://x.test/", method: "POST", headers: [], hasBody: true }, body);

      const openCall = invoke.mock.calls.find((c) => c[0] === "net_fetch_open")!;
      const { payload } = decodeBinaryEnvelope(openCall[1] as Uint8Array);
      expect(Array.from(payload)).toEqual([9, 8, 7]);
    });
  });
});
