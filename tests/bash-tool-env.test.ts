import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { BashToolEnv, type AssetServingInvoke } from "../src/agent/bash-tool-env";

// Bytes of src-tauri/resources/wasm/tiny-exit.wasm (96 bytes, checked in).
// Inlined to avoid the node:fs alias (vitest.config.ts merges vite.config.ts
// which maps node:fs → the OPFS stub, unavailable in Node env).
// To regenerate: node -e "const {readFileSync}=require('fs');
//   console.log(Array.from(readFileSync('src-tauri/resources/wasm/tiny-exit.wasm')).join(','))"
const TINY_EXIT_BYTES = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 8, 2, 96, 1, 127, 0, 96, 0, 0, 2, 36, 1,
  22, 119, 97, 115, 105, 95, 115, 110, 97, 112, 115, 104, 111, 116, 95, 112,
  114, 101, 118, 105, 101, 119, 49, 9, 112, 114, 111, 99, 95, 101, 120, 105,
  116, 0, 0, 3, 2, 1, 1, 5, 3, 1, 0, 1, 7, 19, 2, 6, 95, 115, 116, 97, 114,
  116, 0, 1, 6, 109, 101, 109, 111, 114, 121, 2, 0, 10, 8, 1, 6, 0, 65, 0, 16,
  0, 11,
]);

describe("BashToolEnv", () => {
  let originalPromising: unknown;

  beforeEach(() => {
    originalPromising = (WebAssembly as Record<string, unknown>).promising;
  });

  afterEach(() => {
    (WebAssembly as Record<string, unknown>).promising = originalPromising;
  });

  it("is degraded if JSPI is unavailable", async () => {
    (WebAssembly as Record<string, unknown>).promising = undefined;
    const invoke: AssetServingInvoke = vi.fn();
    const env = new BashToolEnv(invoke);
    await env.initialize(["tiny-exit.wasm"]);
    expect(env.degraded).toBe(true);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("compiles and caches WASM modules when JSPI is present", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const invoke = vi.fn().mockResolvedValue(TINY_EXIT_BYTES);
    const env = new BashToolEnv(invoke);
    await env.initialize(["tiny-exit.wasm"]);
    expect(env.degraded).toBe(false);
    expect(env.getModule("tiny-exit.wasm")).toBeInstanceOf(WebAssembly.Module);
    expect(invoke).toHaveBeenCalledWith("asset_serving", { name: "tiny-exit.wasm" });
  });

  it("returns undefined for missing assets without throwing", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const invoke = vi
      .fn()
      .mockRejectedValue(new Error("asset_serving: file not found"));
    const env = new BashToolEnv(invoke);
    await env.initialize(["tiny-exit.wasm"]);
    // Individual load failure warns but doesn't disable the whole env or throw.
    expect(env.getModule("tiny-exit.wasm")).toBeUndefined();
  });

  it("getCapabilities() reports loaded and failed binary names", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const invoke = vi
      .fn()
      .mockResolvedValueOnce(TINY_EXIT_BYTES)
      .mockRejectedValueOnce(new Error("not bundled"));
    const env = new BashToolEnv(invoke);
    await env.initialize(["tiny-exit.wasm", "missing.wasm"]);
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(false);
    expect(caps.loaded).toEqual(["tiny-exit.wasm"]);
    expect(caps.failed).toEqual([{ name: "missing.wasm", reason: "not bundled" }]);
  });

  it("getCapabilities() reports degraded with empty arrays when JSPI is absent", async () => {
    (WebAssembly as Record<string, unknown>).promising = undefined;
    const invoke = vi.fn();
    const env = new BashToolEnv(invoke);
    await env.initialize(["tiny-exit.wasm"]);
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(true);
    expect(caps.loaded).toEqual([]);
    expect(caps.failed).toEqual([]);
  });
});
