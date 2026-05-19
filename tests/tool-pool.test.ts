/**
 * Unit tests for ToolPool — run, abort, timeout, crash.
 *
 * Vitest runs in Node. The browser Worker global is not available natively.
 * We mock globalThis.Worker with a simple fake that:
 *   - Captures the onmessage handler assigned by ToolPool.
 *   - Exposes simulateMessage() so tests can push ToolWorkerMessages in.
 *   - Tracks terminate() calls.
 *   - Exposes lastMessage so tests can inspect what was sent to the worker.
 *
 * The actual src/tool-worker/entry.ts is NOT executed in unit tests;
 * it is exercised end-to-end on the Android emulator (Task 6).
 */

import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import type { ToolWorkerMessage } from "../src/agent/tool-pool-protocol";

// ---------------------------------------------------------------------------
// Fake Worker implementation
// ---------------------------------------------------------------------------

type FakeWorkerInstance = {
  onmessage: ((ev: { data: unknown }) => void) | null;
  onerror: ((ev: { message?: string }) => void) | null;
  postMessage: (data: unknown) => void;
  terminate: () => void;
  simulateMessage: (msg: ToolWorkerMessage) => void;
  terminated: boolean;
  sentMessages: unknown[];
};

let createdWorkers: FakeWorkerInstance[] = [];

function makeFakeWorkerClass() {
  return class FakeWorker {
    onmessage: ((ev: { data: unknown }) => void) | null = null;
    onerror: ((ev: { message?: string }) => void) | null = null;
    terminated = false;
    sentMessages: unknown[] = [];

    constructor(_url: URL | string, _opts?: WorkerOptions) {
      // Register this instance so tests can access it.
      createdWorkers.push(this as unknown as FakeWorkerInstance);
    }

    postMessage(data: unknown) {
      this.sentMessages.push(data);
    }

    terminate() {
      this.terminated = true;
    }

    /** Test helper: deliver a message from the worker side to the pool. */
    simulateMessage(msg: ToolWorkerMessage) {
      this.onmessage?.({ data: msg });
    }
  } as unknown as typeof Worker;
}

// ---------------------------------------------------------------------------
// Setup / teardown
// ---------------------------------------------------------------------------

let originalWorker: typeof Worker | undefined;

beforeEach(() => {
  createdWorkers = [];
  originalWorker = globalThis.Worker;
  globalThis.Worker = makeFakeWorkerClass();
});

afterEach(() => {
  vi.useRealTimers();
  if (originalWorker !== undefined) {
    globalThis.Worker = originalWorker;
  }
});

// ---------------------------------------------------------------------------
// Helper: build minimal run opts (no real WASM needed — mock worker ignores it)
// ---------------------------------------------------------------------------

function fakeModule(): WebAssembly.Module {
  // Any object that satisfies the type; the mock worker never uses it.
  return {} as WebAssembly.Module;
}

function runOpts() {
  return {
    module: fakeModule(),
    args: ["wash", "-c", "echo hi"],
    env: {},
    stdin: new Uint8Array(),
    cwd: "/work",
    preopens: { "/tmp": "memfs" as const, "/work": "tauri" as const },
  };
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("ToolPool", () => {
  it("creates a worker on first run and sends a Run message", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());

    expect(runId).toBe("run-1");
    expect(createdWorkers).toHaveLength(1);

    const w = createdWorkers[0]!;
    expect(w.sentMessages).toHaveLength(1);
    const sent = w.sentMessages[0] as { type: string; runId: string };
    expect(sent.type).toBe("run");
    expect(sent.runId).toBe("run-1");

    // Resolve the run so the promise doesn't leak.
    w.simulateMessage({ type: "done", runId, exitCode: 0 });
    const r = await result;
    expect(r.exitCode).toBe(0);
  });

  it("returns stdout + stderr concatenated from multiple chunks", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    const w = createdWorkers[0]!;

    // Send two stdout chunks and one stderr chunk, then done.
    const enc = new TextEncoder();
    w.simulateMessage({ type: "stdout", runId, chunk: enc.encode("hel") });
    w.simulateMessage({ type: "stdout", runId, chunk: enc.encode("lo\n") });
    w.simulateMessage({ type: "stderr", runId, chunk: enc.encode("warn\n") });
    w.simulateMessage({ type: "done", runId, exitCode: 0 });

    const r = await result;
    expect(new TextDecoder().decode(r.stdout)).toBe("hello\n");
    expect(new TextDecoder().decode(r.stderr)).toBe("warn\n");
    expect(r.exitCode).toBe(0);
  });

  it("rejects the result promise when the worker reports a crash", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    const w = createdWorkers[0]!;

    w.simulateMessage({ type: "crashed", runId, error: "OOM in WASM" });

    await expect(result).rejects.toThrow("Tool worker crashed: OOM in WASM");
    // Worker should have been terminated and slot freed.
    expect(w.terminated).toBe(true);
  });

  it("frees the worker slot after completion so a second run reuses it", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId: r1, result: res1 } = await pool.run(runOpts());
    const w1 = createdWorkers[0]!;
    w1.simulateMessage({ type: "done", runId: r1, exitCode: 0 });
    await res1;

    // Second run — same slot, same worker (not terminated).
    const { runId: r2, result: res2 } = await pool.run(runOpts());
    expect(createdWorkers).toHaveLength(1); // no new worker spawned
    const w2 = createdWorkers[0]!;
    w2.simulateMessage({ type: "done", runId: r2, exitCode: 0 });
    await res2;

    expect(r2).toBe("run-2");
  });

  it("throws synchronously when all 4 slots are occupied", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    // Kick off 4 runs without completing them.
    const handles: Array<{ runId: string; result: Promise<unknown> }> = [];
    for (let i = 0; i < 4; i++) {
      handles.push(await pool.run(runOpts()));
    }

    // Fifth run should throw.
    await expect(pool.run(runOpts())).rejects.toThrow("ToolPool: no free slots");

    // Clean up — resolve all pending runs.
    for (const { runId, result } of handles) {
      createdWorkers
        .find((w) => w.sentMessages.some((m) => (m as { runId: string }).runId === runId))
        ?.simulateMessage({ type: "done", runId, exitCode: 0 });
      await result;
    }
  });

  it("times out after 5 minutes and resolves with killed='timeout'", async () => {
    vi.useFakeTimers();
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { result } = await pool.run(runOpts());

    // Advance time past the 5-minute timeout.
    vi.advanceTimersByTime(5 * 60 * 1000 + 1);

    const r = await result;
    expect(r.killed).toBe("timeout");
    expect(r.exitCode).toBeNull();

    // Worker should have been terminated.
    const w = createdWorkers[0]!;
    expect(w.terminated).toBe(true);
  });

  it("spawns a replacement worker after a timeout", async () => {
    vi.useFakeTimers();
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { result: res1 } = await pool.run(runOpts());
    vi.advanceTimersByTime(5 * 60 * 1000 + 1);
    await res1;

    // After timeout, slot is freed — next run should spawn a new worker.
    vi.useRealTimers();
    const { runId: r2, result: res2 } = await pool.run(runOpts());
    expect(createdWorkers).toHaveLength(2); // new worker spawned
    createdWorkers[1]!.simulateMessage({ type: "done", runId: r2, exitCode: 0 });
    await res2;
  });

  it("rejects the pending run and frees the slot when worker.onerror fires", async () => {
    const { ToolPool, WorkerCrashedError } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { result } = await pool.run(runOpts());
    const w = createdWorkers[0]!;

    // Simulate a worker-level error (e.g. JSPI busy-spin, uncaught exception).
    w.onerror?.({ message: "Script error in wash.wasm" });

    await expect(result).rejects.toThrow("Worker crashed: Script error in wash.wasm");
    await expect(result).rejects.toBeInstanceOf(WorkerCrashedError);

    // Worker should have been terminated.
    expect(w.terminated).toBe(true);

    // Slot should be free — next run must succeed without "no free slots".
    const { runId: r2, result: res2 } = await pool.run(runOpts());
    expect(createdWorkers).toHaveLength(2); // new worker spawned for freed slot
    createdWorkers[1]!.simulateMessage({ type: "done", runId: r2, exitCode: 0 });
    await res2;
  });

  it("onerror without a pending run just frees the slot (no uncaught rejection)", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    // Kick off a run and complete it first.
    const { runId, result } = await pool.run(runOpts());
    const w = createdWorkers[0]!;
    w.simulateMessage({ type: "done", runId, exitCode: 0 });
    await result;

    // Now fire onerror with no pending run. Should not throw.
    expect(() => w.onerror?.({ message: "late error" })).not.toThrow();
  });
});
