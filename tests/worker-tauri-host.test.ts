/**
 * Unit tests for the spawn_child_worker proxy case in worker-tauri-host.ts.
 *
 * attachWorkerTauriHost is the main-thread half of the Tauri IPC proxy. These
 * tests verify that:
 *   - spawn_child_worker spawns a new Worker, creates a MessageChannel, and
 *     transfers port1 back to the agent worker.
 *   - The host logs the moduleName (informational) and wires port2 relaying.
 *   - Worker.onerror during evaluation sends child_worker_crashed so the
 *     spawnChildWorker() promise rejects fast.
 *   - spawn_tool_worker still works correctly alongside the new case (no
 *     regression).
 *
 * We run in Node (vitest default env). Worker / MessageChannel are not
 * available in Node, so we substitute lightweight fakes.
 */

import { describe, expect, it, vi, beforeEach } from "vitest";

// ---------------------------------------------------------------------------
// Minimal Node-compatible fakes for Worker and MessageChannel
// ---------------------------------------------------------------------------

type MockWorker = {
  onmessage: ((ev: { data: unknown }) => void) | null;
  onerror: ((ev: { message: string }) => void) | null;
  postMessage: (data: unknown) => void;
  sentMessages: unknown[];
  simulateMessage: (data: unknown) => void;
  simulateError: (message: string) => void;
};

type MockPort = {
  onmessage: ((ev: { data: unknown }) => void) | null;
  postMessage: (data: unknown) => void;
  start: () => void;
  close: () => void;
  sentMessages: unknown[];
  simulateMessage: (data: unknown) => void;
};

function makeMockWorker(): MockWorker {
  const w: MockWorker = {
    onmessage: null,
    onerror: null,
    sentMessages: [],
    postMessage(data: unknown) { this.sentMessages.push(data); },
    simulateMessage(data: unknown) { this.onmessage?.({ data }); },
    simulateError(message: string) { this.onerror?.({ message }); },
  };
  return w;
}

function makeMockPort(): MockPort {
  const p: MockPort = {
    onmessage: null,
    sentMessages: [],
    postMessage(data: unknown) { this.sentMessages.push(data); },
    start() { /* no-op */ },
    close() { /* no-op */ },
    simulateMessage(data: unknown) { this.onmessage?.({ data }); },
  };
  return p;
}

// ---------------------------------------------------------------------------
// Mock MessageChannel: pairs two MockPorts
// ---------------------------------------------------------------------------

type MockMessageChannel = {
  port1: MockPort;
  port2: MockPort;
};

function makeMockMessageChannel(): MockMessageChannel {
  const port1 = makeMockPort();
  const port2 = makeMockPort();
  return { port1, port2 };
}

// ---------------------------------------------------------------------------
// Helpers to exercise the host handler via raw postMessage simulation
// ---------------------------------------------------------------------------

/**
 * Build a fake agent-worker object: tracks all messages the host posts back
 * to it, and provides a way to inject proxy messages.
 */
type FakeAgentWorker = {
  onmessage: ((ev: { data: unknown }) => void) | null;
  postMessage: (data: unknown, transfer?: Transferable[]) => void;
  addEventListener: (type: "message", fn: (e: { data: unknown }) => void) => void;
  sentMessages: Array<{ data: unknown; transfer?: Transferable[] }>;
  simulateMessage: (data: unknown) => void;
};

function makeFakeAgentWorker(): FakeAgentWorker {
  const listeners: Array<(e: { data: unknown }) => void> = [];
  const w: FakeAgentWorker = {
    onmessage: null,
    sentMessages: [],
    postMessage(data: unknown, transfer?: Transferable[]) {
      this.sentMessages.push({ data, transfer });
    },
    addEventListener(_type: "message", fn: (e: { data: unknown }) => void) {
      listeners.push(fn);
    },
    simulateMessage(data: unknown) {
      for (const fn of listeners) fn({ data });
    },
  };
  return w;
}

// ---------------------------------------------------------------------------
// Under test
// ---------------------------------------------------------------------------

// attachWorkerTauriHost imports `@tauri-apps/api/core` and a Worker URL.
// We intercept those at the module level.
//
// Note: this file tests the internal dispatch logic. We extract and exercise
// the `handle()` function directly by reconstructing the same shape that
// attachWorkerTauriHost uses internally. Because that function is a closure,
// we test it indirectly via the event-dispatch path.

describe("attachWorkerTauriHost — spawn_child_worker", () => {
  let createdWorkers: MockWorker[];
  let createdChannels: MockMessageChannel[];

  beforeEach(() => {
    createdWorkers = [];
    createdChannels = [];
    vi.resetModules();

    // Stub @tauri-apps/api/core so the module can be imported in Node.
    vi.doMock("@tauri-apps/api/core", () => ({
      invoke: vi.fn(),
      transformCallback: vi.fn((fn: (data: unknown) => void, once?: boolean) => {
        void fn; void once;
        return 42;
      }),
    }));

    // Stub the tool-worker URL import (Vite ?worker&url is not available in Node).
    vi.doMock("../src/tool-worker/entry.ts?worker&url", () => ({
      default: "mocked-tool-worker-url",
    }));

    // Override the global Worker constructor with our factory.
    (globalThis as Record<string, unknown>).Worker = vi.fn(() => {
      const w = makeMockWorker();
      createdWorkers.push(w);
      return w;
    });

    // Override MessageChannel with our factory.
    (globalThis as Record<string, unknown>).MessageChannel = vi.fn(() => {
      const ch = makeMockMessageChannel();
      createdChannels.push(ch);
      return ch;
    });

    // Stub URL constructor to avoid 'Invalid URL' on the relative worker URL.
    (globalThis as Record<string, unknown>).URL = vi.fn(() => ({ href: "mocked" }));
  });

  it("spawns a fresh Worker and transfers port1 for spawn_child_worker", async () => {
    const agentWorker = makeFakeAgentWorker();
    const { attachWorkerTauriHost } = await import("../src/lib/worker-tauri-host");
    attachWorkerTauriHost(agentWorker as unknown as Worker);

    agentWorker.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker",
      id: 7,
      moduleName: "coreutils.wasm",
    });

    // Give microtasks a chance to run.
    await Promise.resolve();
    await Promise.resolve();

    // A new Worker must have been created.
    expect(createdWorkers).toHaveLength(1);

    // A MessageChannel must have been created.
    expect(createdChannels).toHaveLength(1);

    // The host must have posted a spawn_child_worker_response back.
    const response = agentWorker.sentMessages.find(
      (m) => (m.data as { kind?: string }).kind === "spawn_child_worker_response",
    );
    expect(response).toBeDefined();
    expect((response!.data as { id: number }).id).toBe(7);
    // port1 should have been transferred.
    expect(response!.transfer).toBeDefined();
    expect(response!.transfer).toHaveLength(1);
    // No error field.
    expect((response!.data as { error?: unknown }).error).toBeUndefined();
  });

  it("routes onerror after port transfer as { type: 'crashed' } on port2 (not child_worker_crashed proxy)", async () => {
    // In practice, Worker.onerror for module-evaluation failures fires
    // asynchronously — after the synchronous spawn_child_worker_response has
    // already been posted, so `transferred` is already true.  The host must
    // route the error through port2 (→ received on port1 by spawnViaPort)
    // rather than the now-stale child_worker_crashed proxy path.
    const agentWorker = makeFakeAgentWorker();
    const { attachWorkerTauriHost } = await import("../src/lib/worker-tauri-host");
    attachWorkerTauriHost(agentWorker as unknown as Worker);

    agentWorker.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker",
      id: 9,
      moduleName: "broken.wasm",
    });

    await Promise.resolve();
    await Promise.resolve();

    // Simulate the child worker failing to load (fires after transfer).
    const childWorker = createdWorkers[0]!;
    const channel = createdChannels[0]!;
    childWorker.simulateError("SyntaxError: unexpected token");

    // The host must NOT have sent a child_worker_crashed proxy message
    // (pendingChildSpawns is already cleared at this point).
    const crashedProxy = agentWorker.sentMessages.filter(
      (m) => (m.data as { kind?: string }).kind === "child_worker_crashed",
    );
    expect(crashedProxy, "child_worker_crashed proxy must not fire when already transferred").toHaveLength(0);

    // Instead, port2 must have received { type: "crashed" } so spawnViaPort
    // can reject the pending run.
    const port2CrashedMsg = channel.port2.sentMessages.find(
      (m) => (m as { type?: string }).type === "crashed",
    );
    expect(port2CrashedMsg, "port2 must receive { type: 'crashed' } for evaluation-time crash").toBeDefined();
    expect((port2CrashedMsg as { error?: string }).error).toContain("SyntaxError");
  });

  it("falls back to error message in spawn_child_worker_response when Worker constructor throws", async () => {
    // Make the Worker constructor throw synchronously.
    (globalThis as Record<string, unknown>).Worker = vi.fn(() => {
      throw new Error("Worker not available");
    });

    const agentWorker = makeFakeAgentWorker();
    const { attachWorkerTauriHost } = await import("../src/lib/worker-tauri-host");
    attachWorkerTauriHost(agentWorker as unknown as Worker);

    agentWorker.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker",
      id: 11,
      moduleName: "coreutils.wasm",
    });

    await Promise.resolve();
    await Promise.resolve();

    const response = agentWorker.sentMessages.find(
      (m) => (m.data as { kind?: string }).kind === "spawn_child_worker_response",
    );
    expect(response).toBeDefined();
    expect((response!.data as { id: number }).id).toBe(11);
    expect((response!.data as { error: string }).error).toContain("Worker not available");
  });

  it("routes late crash (onerror after port transfer) as { type: 'crashed' } on port2", async () => {
    const agentWorker = makeFakeAgentWorker();
    const { attachWorkerTauriHost } = await import("../src/lib/worker-tauri-host");
    attachWorkerTauriHost(agentWorker as unknown as Worker);

    agentWorker.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker",
      id: 17,
      moduleName: "coreutils.wasm",
    });

    await Promise.resolve();
    await Promise.resolve();

    // Confirm the port was transferred successfully.
    const response = agentWorker.sentMessages.find(
      (m) => (m.data as { kind?: string }).kind === "spawn_child_worker_response",
    );
    expect(response).toBeDefined();
    expect((response!.data as { error?: unknown }).error).toBeUndefined();

    const childWorker = createdWorkers[0]!;
    const channel = createdChannels[0]!;

    // Now simulate a late crash (onerror fires AFTER the port was transferred).
    childWorker.simulateError("RuntimeError: out of memory");

    // The host should NOT have sent a child_worker_crashed proxy message
    // (that's only for pre-transfer crashes).
    const crashedProxy = agentWorker.sentMessages.filter(
      (m) => (m.data as { kind?: string }).kind === "child_worker_crashed",
    );
    expect(crashedProxy, "child_worker_crashed proxy must not fire for late crashes").toHaveLength(0);

    // Instead, port2 should have received a { type: "crashed" } protocol message
    // so spawnViaPort (listening on port1) can reject the pending run.
    const port2CrashedMsg = channel.port2.sentMessages.find(
      (m) => (m as { type?: string }).type === "crashed",
    );
    expect(port2CrashedMsg, "port2 must receive { type: 'crashed' } for late crash").toBeDefined();
    expect((port2CrashedMsg as { error?: string }).error).toContain("RuntimeError");
  });

  it("port2 relays messages from child worker to port2", async () => {
    const agentWorker = makeFakeAgentWorker();
    const { attachWorkerTauriHost } = await import("../src/lib/worker-tauri-host");
    attachWorkerTauriHost(agentWorker as unknown as Worker);

    agentWorker.simulateMessage({
      __tauri: true,
      kind: "spawn_child_worker",
      id: 13,
      moduleName: "coreutils.wasm",
    });

    await Promise.resolve();
    await Promise.resolve();

    const childWorker = createdWorkers[0]!;
    const channel = createdChannels[0]!;

    // Message from child worker → port2.
    childWorker.simulateMessage({ type: "stdout", data: "hello" });
    expect(channel.port2.sentMessages).toContainEqual({ type: "stdout", data: "hello" });

    // Message from port2 → child worker.
    channel.port2.simulateMessage({ type: "run", runId: "r1" });
    expect(childWorker.sentMessages).toContainEqual({ type: "run", runId: "r1" });
  });

  it("spawn_tool_worker still works (no regression)", async () => {
    const agentWorker = makeFakeAgentWorker();
    const { attachWorkerTauriHost } = await import("../src/lib/worker-tauri-host");
    attachWorkerTauriHost(agentWorker as unknown as Worker);

    agentWorker.simulateMessage({
      __tauri: true,
      kind: "spawn_tool_worker",
      id: 3,
    });

    await Promise.resolve();
    await Promise.resolve();

    expect(createdWorkers).toHaveLength(1);
    const response = agentWorker.sentMessages.find(
      (m) => (m.data as { kind?: string }).kind === "spawn_tool_worker_response",
    );
    expect(response).toBeDefined();
    expect((response!.data as { id: number }).id).toBe(3);
    expect((response!.data as { error?: unknown }).error).toBeUndefined();
  });
});
