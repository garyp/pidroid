/**
 * Unit tests for the `bash_capabilities` Pi RPC event pipeline (Item 1) and
 * the replay-buffer behaviour for `extension_error` and `bash_capabilities`
 * in PiRpcClient (Item 2).
 *
 * Tests verify:
 *  1. BashToolEnv.getCapabilities() returns correct per-binary load results.
 *  2. server.emit({ type: "bash_capabilities", ... }) delivers to PiRpcClient
 *     subscribers via onBashCapabilities().
 *  3. Late subscribers receive replayed bash_capabilities via onBashCapabilities().
 *  4. extension_error events are buffered and replayed to late subscribers.
 *  5. Replay buffer is bounded (last 50 extension_error events).
 *  6. attach() clears both replay caches.
 */
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { BashToolEnv, type ModuleLoader } from "../src/agent/bash-tool-env";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import { PiRpcClient } from "../src/pi-rpc/client";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

// ---------------------------------------------------------------------------
// Suppress node-fs and Tauri stubs
// ---------------------------------------------------------------------------

vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  readFileSync: vi.fn().mockReturnValue(new Uint8Array(0)),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

// ---------------------------------------------------------------------------
// Tiny valid WASM bytes (same as bash-tool-env.test.ts)
// ---------------------------------------------------------------------------

const TINY_EXIT_BYTES = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 8, 2, 96, 1, 127, 0, 96, 0, 0, 2, 36, 1,
  22, 119, 97, 115, 105, 95, 115, 110, 97, 112, 115, 104, 111, 116, 95, 112,
  114, 101, 118, 105, 101, 119, 49, 9, 112, 114, 111, 99, 95, 101, 120, 105,
  116, 0, 0, 3, 2, 1, 1, 5, 3, 1, 0, 1, 7, 19, 2, 6, 95, 115, 116, 97, 114,
  116, 0, 1, 6, 109, 101, 109, 111, 114, 121, 2, 0, 10, 8, 1, 6, 0, 65, 0, 16,
  0, 11,
]);

// ---------------------------------------------------------------------------
// BashToolEnv.getCapabilities() tests (Item 1 — part a)
// ---------------------------------------------------------------------------

describe("BashToolEnv.getCapabilities()", () => {
  let originalPromising: unknown;

  beforeEach(() => {
    originalPromising = (WebAssembly as Record<string, unknown>).promising;
  });

  afterEach(() => {
    (WebAssembly as Record<string, unknown>).promising = originalPromising;
  });

  it("reports degraded when JSPI is unavailable (no loaded, no failed)", async () => {
    (WebAssembly as Record<string, unknown>).promising = undefined;
    const loader: ModuleLoader = vi.fn();
    const env = new BashToolEnv(["wash.wasm"], loader);
    await env.ensureInitialized();
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(true);
    expect(caps.loaded).toEqual([]);
    expect(caps.failed).toEqual([]);
  });

  it("reports loaded binary names on success", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader: ModuleLoader = async (name) => {
      void name;
      return WebAssembly.compile(TINY_EXIT_BYTES);
    };
    const env = new BashToolEnv(["wash.wasm", "coreutils.wasm"], loader);
    await env.ensureInitialized();
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(false);
    expect(caps.loaded).toEqual(["wash.wasm", "coreutils.wasm"]);
    expect(caps.failed).toEqual([]);
  });

  it("reports failed binary names with reasons on load error", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader: ModuleLoader = async (_name) => {
      throw new Error("compile failed: not found");
    };
    const env = new BashToolEnv(["findutils.wasm"], loader);
    await env.ensureInitialized();
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(false);
    expect(caps.loaded).toEqual([]);
    expect(caps.failed).toEqual([{ name: "findutils.wasm", reason: "compile failed: not found" }]);
  });

  it("tracks both loaded and failed when some binaries succeed and some fail", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader: ModuleLoader = async (name) => {
      if (name === "wash.wasm") return WebAssembly.compile(TINY_EXIT_BYTES);
      throw new Error("not bundled");
    };
    const env = new BashToolEnv(["wash.wasm", "findutils.wasm"], loader);
    await env.ensureInitialized();
    const caps = env.getCapabilities();
    expect(caps.loaded).toEqual(["wash.wasm"]);
    expect(caps.failed).toEqual([{ name: "findutils.wasm", reason: "not bundled" }]);
  });
});

// ---------------------------------------------------------------------------
// Fake session + runtime (same minimal pattern as pi-rpc-credential-notify.test.ts)
// ---------------------------------------------------------------------------

function makeFakeSession() {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-bash-caps-test",
    messages: [],
    sessionManager: { getLeafId: vi.fn().mockReturnValue("leaf-1"), getSessionDir: vi.fn() },
    subscribe: vi.fn().mockReturnValue(() => {}),
    prompt: vi.fn(),
    abort: vi.fn(),
    setModel: vi.fn(),
    setSessionName: vi.fn(),
    compact: vi.fn(),
    setAutoCompactionEnabled: vi.fn(),
    steer: vi.fn(),
    followUp: vi.fn(),
    clearQueue: vi.fn(),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn(),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({}),
    exportToJsonl: vi.fn(),
    exportToHtml: vi.fn(),
    modelRegistry: { getAvailable: vi.fn().mockReturnValue([]) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
  } as any;
}

function makeFakeRuntime(session: ReturnType<typeof makeFakeSession>) {
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

// ---------------------------------------------------------------------------
// bash_capabilities emit + receive pipeline (Item 1 — part b)
// ---------------------------------------------------------------------------

describe("bash_capabilities event — emit + receive pipeline", () => {
  it("delivers bash_capabilities event to onBashCapabilities subscriber", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const received: PiRpcEvent[] = [];
    client.subscribe((ev) => received.push(ev));

    server.emit({
      type: "bash_capabilities",
      degraded: false,
      loaded: ["wash.wasm"],
      failed: [{ name: "findutils.wasm", reason: "not bundled" }],
    });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const cap = received.find((e) => e.type === "bash_capabilities") as
      | Extract<PiRpcEvent, { type: "bash_capabilities" }>
      | undefined;
    expect(cap).toBeDefined();
    expect(cap!.degraded).toBe(false);
    expect(cap!.loaded).toEqual(["wash.wasm"]);
    expect(cap!.failed).toEqual([{ name: "findutils.wasm", reason: "not bundled" }]);
  });

  it("fires onBashCapabilities handler when the event arrives", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const handler = vi.fn();
    client.onBashCapabilities(handler);

    server.emit({
      type: "bash_capabilities",
      degraded: true,
      loaded: [],
      failed: [],
    });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    expect(handler).toHaveBeenCalledOnce();
    expect(handler).toHaveBeenCalledWith({ degraded: true, loaded: [], failed: [] });
  });

  it("does not deliver bash_capabilities after unsubscribe", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const handler = vi.fn();
    const unsub = client.onBashCapabilities(handler);
    unsub();

    server.emit({ type: "bash_capabilities", degraded: false, loaded: [], failed: [] });
    await new Promise<void>((resolve) => queueMicrotask(resolve));

    // Expect called once with the replay (cached value is null before first emit)
    // and NOT called again for the live event.
    expect(handler).not.toHaveBeenCalled();
  });
});

// ---------------------------------------------------------------------------
// Replay buffer tests (Item 2)
// ---------------------------------------------------------------------------

describe("PiRpcClient replay buffers", () => {
  it("onBashCapabilities replays cached event to late subscriber", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    // Emit BEFORE subscribing
    server.emit({
      type: "bash_capabilities",
      degraded: false,
      loaded: ["wash.wasm"],
      failed: [],
    });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    // Subscribe AFTER the event has arrived
    const handler = vi.fn();
    client.onBashCapabilities(handler);

    // Handler should have been called immediately with the cached event
    expect(handler).toHaveBeenCalledOnce();
    expect(handler).toHaveBeenCalledWith({
      degraded: false,
      loaded: ["wash.wasm"],
      failed: [],
    });
  });

  it("onBashCapabilities only replays the latest cached event (single-shot)", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    server.emit({ type: "bash_capabilities", degraded: true, loaded: [], failed: [] });
    server.emit({ type: "bash_capabilities", degraded: false, loaded: ["wash.wasm"], failed: [] });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const handler = vi.fn();
    client.onBashCapabilities(handler);

    expect(handler).toHaveBeenCalledOnce();
    // Only the latest is replayed
    expect(handler).toHaveBeenCalledWith({
      degraded: false,
      loaded: ["wash.wasm"],
      failed: [],
    });
  });

  it("onExtensionError replays buffered events to late subscriber", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    // Emit two extension_error events BEFORE subscribing
    server.emit({ type: "extension_error", source: "/ext/a.js", message: "Error A" });
    server.emit({ type: "extension_error", source: "/ext/b.js", message: "Error B" });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    // Subscribe AFTER — should receive both replayed immediately
    const received: Array<{ source: string; message: string }> = [];
    client.onExtensionError((source, message) => received.push({ source, message }));

    expect(received).toEqual([
      { source: "/ext/a.js", message: "Error A" },
      { source: "/ext/b.js", message: "Error B" },
    ]);
  });

  it("onExtensionError buffer is bounded at 50 — oldest events are dropped", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    // Emit 52 extension_error events
    for (let i = 0; i < 52; i++) {
      server.emit({ type: "extension_error", source: `/ext/${i}.js`, message: `Error ${i}` });
    }

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const received: Array<{ source: string; message: string }> = [];
    client.onExtensionError((source, message) => received.push({ source, message }));

    // Buffer holds last 50; first 2 are dropped
    expect(received).toHaveLength(50);
    expect(received[0]!.source).toBe("/ext/2.js");
    expect(received[49]!.source).toBe("/ext/51.js");
  });

  it("attach() clears replay caches for bash_capabilities and extension_error", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    // Emit events before attach()
    server.emit({ type: "bash_capabilities", degraded: false, loaded: ["wash.wasm"], failed: [] });
    server.emit({ type: "extension_error", source: "/ext/a.js", message: "old error" });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    // Attach a new port — should clear caches
    const { port1: newPort1 } = createInMemoryChannel();
    client.attach(newPort1 as any);

    // Late-subscribe after attach — should get nothing (caches cleared)
    const bashHandler = vi.fn();
    const extHandler = vi.fn();
    client.onBashCapabilities(bashHandler);
    client.onExtensionError(extHandler);

    expect(bashHandler).not.toHaveBeenCalled();
    expect(extHandler).not.toHaveBeenCalled();
  });
});
