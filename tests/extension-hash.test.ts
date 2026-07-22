import { describe, it, expect } from "vitest";
import { sha256Hex } from "../src/agent/extension-hash";

describe("sha256Hex", () => {
  it("hashes UTF-8 bytes to lowercase hex (known vector)", async () => {
    // SHA-256("abc") = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
    expect(await sha256Hex("abc")).toBe(
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    );
  });
  it("is stable and differs on any change", async () => {
    const a = await sha256Hex("module.exports = () => {}");
    const b = await sha256Hex("module.exports = () => {} ");
    expect(a).not.toBe(b);
    expect(await sha256Hex("module.exports = () => {}")).toBe(a);
  });
});
