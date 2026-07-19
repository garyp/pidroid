import { describe, expect, it } from "vitest";
import { marshalInvokeArgs } from "../src/lib/binary-marshal";

describe("marshalInvokeArgs", () => {
  it("returns typed arrays and ArrayBuffers by reference, at any depth", () => {
    const bytes = new Uint8Array([0, 255, 254, 1]);
    const buf = new ArrayBuffer(8);
    const input = { a: bytes, nested: { list: [buf, "x"] } };
    const out = marshalInvokeArgs(input) as typeof input;
    expect(out.a).toBe(bytes);
    expect(out.nested.list[0]).toBe(buf);
    expect(out).not.toBe(input); // plain objects are copied
  });

  it("passes a bare Uint8Array through unchanged (raw invoke body)", () => {
    const bytes = new Uint8Array([1, 2, 3]);
    expect(marshalInvokeArgs(bytes)).toBe(bytes);
  });

  it("rewrites marker strings when a rewriter is provided", () => {
    const out = marshalInvokeArgs(
      { onEvent: "__CHANNEL__:7", deep: ["__CHANNEL__:7"] },
      (s) => (s === "__CHANNEL__:7" ? "__CHANNEL__:99" : s),
    );
    expect(out).toEqual({ onEvent: "__CHANNEL__:99", deep: ["__CHANNEL__:99"] });
  });

  it("serializes objects with toJSON (Channel-like) before walking", () => {
    const channelLike = { id: 5, toJSON: () => "__CHANNEL__:5" };
    const out = marshalInvokeArgs({ onEvent: channelLike });
    expect(out).toEqual({ onEvent: "__CHANNEL__:5" });
  });

  it("preserves null/undefined/primitives and drops nothing", () => {
    const input = { n: null, u: undefined, b: true, x: 4, s: "s" };
    expect(marshalInvokeArgs(input)).toEqual(input);
    expect(marshalInvokeArgs(null)).toBeNull();
  });
});
