import { describe, expect, it } from "vitest";
import {
  wrapBinaryInvokeBody,
  decodeBinaryEnvelope,
  encodeBinaryEnvelope,
  invokeResultToBytes,
} from "../src/lib/binary-envelope";

describe("binary envelope", () => {
  it("round-trips meta + payload", () => {
    const payload = new Uint8Array([0, 255, 128, 7]);
    const bytes = encodeBinaryEnvelope({ path: "/work/α.bin" }, payload);
    const { meta, payload: out } = decodeBinaryEnvelope(bytes);
    expect(meta).toEqual({ path: "/work/α.bin" });
    expect(Array.from(out)).toEqual([0, 255, 128, 7]);
  });

  it("has the documented byte layout (u32 LE meta length)", () => {
    const bytes = encodeBinaryEnvelope({}, new Uint8Array([9]));
    // meta JSON is "{}" (2 bytes)
    expect(Array.from(bytes.slice(0, 4))).toEqual([2, 0, 0, 0]);
    expect(bytes[4]).toBe("{".charCodeAt(0));
    expect(bytes[6]).toBe(9);
  });

  it("round-trips an empty payload", () => {
    const { meta, payload } = decodeBinaryEnvelope(encodeBinaryEnvelope({ a: 1 }, new Uint8Array(0)));
    expect(meta).toEqual({ a: 1 });
    expect(payload.length).toBe(0);
  });

  it("rejects truncated envelopes", () => {
    expect(() => decodeBinaryEnvelope(new Uint8Array([1, 0]))).toThrow(/envelope/i);
    // header says 100 bytes of meta but only 1 follows
    expect(() => decodeBinaryEnvelope(new Uint8Array([100, 0, 0, 0, 123]))).toThrow(/envelope/i);
  });
});

describe("invokeResultToBytes", () => {
  it("accepts ArrayBuffer and Uint8Array", () => {
    expect(Array.from(invokeResultToBytes(new Uint8Array([1, 2]).buffer))).toEqual([1, 2]);
    const u8 = new Uint8Array([3]);
    expect(invokeResultToBytes(u8)).toBe(u8);
  });

  it("decodes a base64 string (service-bridge shim)", () => {
    // btoa("\x00\xff\x01")
    expect(Array.from(invokeResultToBytes("AP8B"))).toEqual([0, 255, 1]);
  });

  it("rejects anything else with a clear error", () => {
    expect(() => invokeResultToBytes(42)).toThrow(/binary invoke result/);
    expect(() => invokeResultToBytes({ 0: 1 })).toThrow(/binary invoke result/);
  });
});

describe("wrapBinaryInvokeBody", () => {
  it("passes bytes through untouched off Android (raw invoke body)", () => {
    const bytes = new Uint8Array([0, 255, 1]);
    expect(wrapBinaryInvokeBody(bytes, false)).toBe(bytes);
  });

  it("wraps bytes as the __pidroidRawBase64 marker on Android", () => {
    const wrapped = wrapBinaryInvokeBody(new Uint8Array([0, 255, 128, 7]), true);
    expect(wrapped).toEqual({ __pidroidRawBase64: "AP+ABw==" });
  });

  it("handles empty and large buffers (chunked encoding, no arg-limit overflow)", () => {
    expect(wrapBinaryInvokeBody(new Uint8Array(0), true)).toEqual({ __pidroidRawBase64: "" });
    const big = new Uint8Array(300_000).fill(65);
    const wrapped = wrapBinaryInvokeBody(big, true) as { __pidroidRawBase64: string };
    expect(atob(wrapped.__pidroidRawBase64).length).toBe(300_000);
  });

  it("defaults the platform check off Android under vitest (node env)", () => {
    const bytes = new Uint8Array([1]);
    expect(wrapBinaryInvokeBody(bytes)).toBe(bytes);
  });
});
