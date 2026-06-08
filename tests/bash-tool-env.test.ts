import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { BashToolEnv, type ModuleLoader } from "../src/agent/bash-tool-env";

// A trivial valid module the mock loader can resolve. Compiled lazily so the
// test environment (Node) can produce a real WebAssembly.Module instance.
const TINY_WAT_BYTES = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, // \0asm + version 1
]);

async function realModule(): Promise<WebAssembly.Module> {
  return WebAssembly.compile(TINY_WAT_BYTES);
}

describe("BashToolEnv", () => {
  let originalPromising: unknown;

  beforeEach(() => {
    originalPromising = (WebAssembly as Record<string, unknown>).promising;
  });

  afterEach(() => {
    (WebAssembly as Record<string, unknown>).promising = originalPromising;
  });

  it("probes JSPI in the constructor and is degraded when absent", () => {
    (WebAssembly as Record<string, unknown>).promising = undefined;
    const loader: ModuleLoader = vi.fn();
    const env = new BashToolEnv(["wash.wasm"], loader);
    expect(env.degraded).toBe(true);
  });

  it("does not call the loader when degraded", async () => {
    (WebAssembly as Record<string, unknown>).promising = undefined;
    const loader = vi.fn() as unknown as ModuleLoader;
    const env = new BashToolEnv(["wash.wasm"], loader);
    await env.ensureInitialized();
    expect(loader).not.toHaveBeenCalled();
    expect(env.getModule("wash.wasm")).toBeUndefined();
  });

  it("compiles each module via the loader on ensureInitialized()", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm", "coreutils.wasm"], loader);
    await env.ensureInitialized();
    expect(env.degraded).toBe(false);
    expect(loader).toHaveBeenCalledWith("wash.wasm");
    expect(loader).toHaveBeenCalledWith("coreutils.wasm");
    expect(env.getModule("wash.wasm")).toBeInstanceOf(WebAssembly.Module);
    expect(env.getModule("coreutils.wasm")).toBeInstanceOf(WebAssembly.Module);
  });

  it("ensureInitialized() is idempotent — loader runs exactly once per module", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm"], loader);
    await Promise.all([env.ensureInitialized(), env.ensureInitialized()]);
    await env.ensureInitialized();
    expect(loader).toHaveBeenCalledTimes(1);
  });

  it("fails fast: a rejected module is recorded in failed, others still load", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (name: string) => {
      if (name === "missing.wasm") throw new Error("not bundled");
      return realModule();
    });
    const env = new BashToolEnv(["wash.wasm", "missing.wasm"], loader);
    await env.ensureInitialized();
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(false);
    expect(caps.loaded).toEqual(["wash.wasm"]);
    expect(caps.failed).toEqual([{ name: "missing.wasm", reason: "not bundled" }]);
    expect(env.getModule("missing.wasm")).toBeUndefined();
  });

  it("getCapabilities() before init reports degraded flag with empty arrays", () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm"], loader);
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(false);
    expect(caps.loaded).toEqual([]);
    expect(caps.failed).toEqual([]);
  });

  it("ready handler fires exactly once after the first ensureInitialized()", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm"], loader);
    const handler = vi.fn();
    env.setReadyHandler(handler);
    await env.ensureInitialized();
    await env.ensureInitialized();
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith({
      degraded: false,
      loaded: ["wash.wasm"],
      failed: [],
    });
  });

  it("does not throw when no ready handler is registered", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm"], loader);
    await expect(env.ensureInitialized()).resolves.toBeUndefined();
  });
});
