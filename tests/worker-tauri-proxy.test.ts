/**
 * Unit tests for the spawnChildWorker() export in worker-tauri-proxy.ts.
 *
 * worker-tauri-proxy installs a fake __TAURI_INTERNALS__ on globalThis and
 * provides exported functions for the agent worker to call. These tests
 * exercise the new spawnChildWorker() API:
 *
 *   - spawnChildWorker(moduleName) posts a spawn_child_worker proxy message
 *     and resolves with the MessagePort when spawn_child_worker_response arrives.
 *   - spawnChildWorker() rejects when the response carries an error.
 *   - spawnChildWorker() rejects when child_worker_crashed arrives for its id.
 *   - Multiple concurrent spawnChildWorker() calls each resolve independently.
 *   - spawnToolWorker() still works correctly (no regression).
 *
 * Because the module registers a `self.addEventListener("message", ...)` at
 * import time, we must fake `self` before importing.
 */

import { describe, expect, it, vi, beforeEach } from "vitest";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

type FakePort = {
  onmessage: ((ev: { data: unknown }) => void) | null;
  sentMessages: unknown[];
  listeners: Array<(e: { data: unknown }) => void>;
  postMessage: (data: unknown) => void;
  addEventListener: (type: "message", fn: (e: { data: unknown }) => void) => void;
  simulateMessage: (data: unknown) => void;
};

function makeFakeSelf(): FakePort {
  const s: FakePort = {
    onmessage: null,
    sentMessages: [],
    listeners: [],
    postMessage(data: unknown) { this.sentMessages.push(data); },
    addEventListener(_type: "message", fn: (e: { data: unknown }) => void) {
      this.listeners.push(fn);
    },
    simulateMessage(data: unknown) {
      for (const fn of this.listeners) fn({ data });
      this.onmessage?.({ data });
    },
  };
  return s;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("spawnChildWorker (worker-tauri-proxy)", () => {
  let fakeSelf: FakePort;

  beforeEach(() => {
    fakeSelf = makeFakeSelf();
    vi.resetModules();

    // Install the fake self BEFORE importing the module so the
    // addEventListener("message") call in the module body picks it up.
    (globalThis as Record<string, unknown>).self = fakeSelf;

    // Also stub out the stubs/process-shim side-effect import.
    vi.doMock("../src/stubs/process-shim", () => ({}));
  });

  it("posts spawn_child_worker and resolves with the transferred port", async () => {
    const { spawnChildWorker } = await import("../src/agent/worker-tauri-proxy");

    const mockPort = { kind: "MessagePort" } as unknown as MessagePort;
    const promise = spawnChildWorker("coreutils.wasm");

    // The module should have posted a spawn_child_worker message.
    const posted = fakeSelf.sentMessages.at(-1) as Record<string, unknown>;
    expect(posted.__tauri).toBe(true);
    expect(posted.kind).toBe("spawn_child_worker");
    expect(posted.moduleName).toBe("coreutils.wasm");
    const spawnId = posted.id as number;
    expect(typeof spawnId).toBe("number");

    // Simulate the main thread responding with a port.
    fakeSelf.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker_response",
      id: spawnId,
      port: mockPort,
    });

    const result = await promise;
    expect(result).toBe(mockPort);
  });

  it("rejects when spawn_child_worker_response carries an error", async () => {
    const { spawnChildWorker } = await import("../src/agent/worker-tauri-proxy");

    const promise = spawnChildWorker("bad-module.wasm");
    const posted = fakeSelf.sentMessages.at(-1) as Record<string, unknown>;
    const spawnId = posted.id as number;

    fakeSelf.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker_response",
      id: spawnId,
      error: "Worker failed to initialize",
    });

    await expect(promise).rejects.toThrow("Worker failed to initialize");
  });

  it("rejects when child_worker_crashed arrives for its spawnId", async () => {
    const { spawnChildWorker } = await import("../src/agent/worker-tauri-proxy");

    const promise = spawnChildWorker("coreutils.wasm");
    const posted = fakeSelf.sentMessages.at(-1) as Record<string, unknown>;
    const spawnId = posted.id as number;

    fakeSelf.simulateMessage({
      __tauri: true,
      kind: "child_worker_crashed",
      spawnId,
      error: "import error: missing export _start",
    });

    await expect(promise).rejects.toThrow("import error: missing export _start");
  });

  it("child_worker_crashed for an unknown spawnId is silently ignored", async () => {
    const { spawnChildWorker } = await import("../src/agent/worker-tauri-proxy");

    // Start one real spawn to ensure pendingChildSpawns has entries.
    const promise = spawnChildWorker("coreutils.wasm");
    const posted = fakeSelf.sentMessages.at(-1) as Record<string, unknown>;
    const realId = posted.id as number;

    // Simulate a crashed event for a DIFFERENT id.
    expect(() => {
      fakeSelf.simulateMessage({
        __tauri: true,
        kind: "child_worker_crashed",
        spawnId: realId + 9999,
        error: "stray crash",
      });
    }).not.toThrow();

    // The real promise should still be pending — resolve it cleanly.
    fakeSelf.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker_response",
      id: realId,
      port: {} as MessagePort,
    });
    await promise;
  });

  it("two concurrent spawnChildWorker calls resolve independently", async () => {
    const { spawnChildWorker } = await import("../src/agent/worker-tauri-proxy");

    const portA = { label: "portA" } as unknown as MessagePort;
    const portB = { label: "portB" } as unknown as MessagePort;

    const promiseA = spawnChildWorker("coreutils.wasm");
    const postedA = fakeSelf.sentMessages.at(-1) as Record<string, unknown>;
    const idA = postedA.id as number;

    const promiseB = spawnChildWorker("findutils.wasm");
    const postedB = fakeSelf.sentMessages.at(-1) as Record<string, unknown>;
    const idB = postedB.id as number;

    expect(idA).not.toBe(idB);

    // Resolve B first.
    fakeSelf.simulateMessage({ __tauri: true, kind: "spawn_child_worker_response", id: idB, port: portB });
    fakeSelf.simulateMessage({ __tauri: true, kind: "spawn_child_worker_response", id: idA, port: portA });

    expect(await promiseA).toBe(portA);
    expect(await promiseB).toBe(portB);
  });

  it("spawnChildWorker and spawnToolWorker use independent id spaces", async () => {
    const { spawnChildWorker, spawnToolWorker } = await import("../src/agent/worker-tauri-proxy");

    const childPromise = spawnChildWorker("coreutils.wasm");
    const toolPromise = spawnToolWorker();

    const messages = fakeSelf.sentMessages.slice(-2) as Array<Record<string, unknown>>;
    const childMsg = messages.find((m) => m.kind === "spawn_child_worker")!;
    const toolMsg = messages.find((m) => m.kind === "spawn_tool_worker")!;

    // Both get id=1 from their independent counters — that's fine; the
    // response kinds are different so they route to separate maps.
    expect(childMsg.moduleName).toBe("coreutils.wasm");

    // Resolve both.
    fakeSelf.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker_response",
      id: childMsg.id,
      port: {} as MessagePort,
    });
    fakeSelf.simulateMessage({
      __tauri: true,
      kind: "spawn_tool_worker_response",
      id: toolMsg.id,
      port: {} as MessagePort,
    });

    await childPromise;
    await toolPromise;
  });

  it("spawnToolWorker still works (no regression)", async () => {
    const { spawnToolWorker } = await import("../src/agent/worker-tauri-proxy");

    const mockPort = {} as MessagePort;
    const promise = spawnToolWorker();

    const posted = fakeSelf.sentMessages.at(-1) as Record<string, unknown>;
    expect(posted.kind).toBe("spawn_tool_worker");
    const id = posted.id as number;

    fakeSelf.simulateMessage({
      __tauri: true,
      kind: "spawn_tool_worker_response",
      id,
      port: mockPort,
    });

    expect(await promise).toBe(mockPort);
  });
});
