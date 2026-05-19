/**
 * Unit tests for ToolPool — run, abort, timeout, crash.
 *
 * Vitest runs in Node. ToolPool now delegates worker spawning to the main
 * thread via spawnToolWorker() (from worker-tauri-proxy). We mock that module
 * to return fake MessagePort-like objects so tests remain self-contained.
 *
 * The actual src/tool-worker/entry.ts is NOT executed in unit tests;
 * it is exercised end-to-end on the Android emulator.
 */

import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import type { ToolWorkerMessage } from "../src/agent/tool-pool-protocol";

// ---------------------------------------------------------------------------
// Fake MessagePort
//
// ToolPool.spawn requests a MessagePort via spawnToolWorker(). We hand back a
// fake port that:
//   - Captures the onmessage handler ToolPool assigns.
//   - Exposes simulateMessage() so tests can push ToolWorkerMessages in.
//   - Tracks close() calls (replaces the old terminate()).
//   - Exposes sentMessages so tests can inspect what was posted.
// ---------------------------------------------------------------------------

type FakePortInstance = {
  onmessage: ((ev: { data: unknown }) => void) | null;
  postMessage: (data: unknown) => void;
  start: () => void;
  close: () => void;
  simulateMessage: (msg: ToolWorkerMessage) => void;
  closed: boolean;
  sentMessages: unknown[];
};

let createdPorts: FakePortInstance[] = [];

function makeFakePort(): FakePortInstance {
  const port: FakePortInstance = {
    onmessage: null,
    closed: false,
    sentMessages: [],
    start() { /* no-op */ },
    postMessage(data: unknown) {
      this.sentMessages.push(data);
    },
    close() {
      this.closed = true;
    },
    simulateMessage(msg: ToolWorkerMessage) {
      this.onmessage?.({ data: msg });
    },
  };
  createdPorts.push(port);
  return port;
}

// ---------------------------------------------------------------------------
// Setup / teardown
// ---------------------------------------------------------------------------

beforeEach(() => {
  createdPorts = [];
  vi.resetModules();
  // Mock worker-tauri-proxy so spawnToolWorker() returns our fake port.
  vi.doMock("../src/agent/worker-tauri-proxy", () => ({
    spawnToolWorker: vi.fn(async () => makeFakePort()),
  }));
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// ---------------------------------------------------------------------------
// Helper: build minimal run opts (no real WASM needed — mock port ignores it)
// ---------------------------------------------------------------------------

function fakeModule(): WebAssembly.Module {
  // Any object that satisfies the type; the mock port never uses it.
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
    expect(createdPorts).toHaveLength(1);

    const p = createdPorts[0]!;
    expect(p.sentMessages).toHaveLength(1);
    const sent = p.sentMessages[0] as { type: string; runId: string };
    expect(sent.type).toBe("run");
    expect(sent.runId).toBe("run-1");

    // Resolve the run so the promise doesn't leak.
    p.simulateMessage({ type: "done", runId, exitCode: 0 });
    const r = await result;
    expect(r.exitCode).toBe(0);
  });

  it("returns stdout + stderr concatenated from multiple chunks", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    const p = createdPorts[0]!;

    // Send two stdout chunks and one stderr chunk, then done.
    const enc = new TextEncoder();
    p.simulateMessage({ type: "stdout", runId, chunk: enc.encode("hel") });
    p.simulateMessage({ type: "stdout", runId, chunk: enc.encode("lo\n") });
    p.simulateMessage({ type: "stderr", runId, chunk: enc.encode("warn\n") });
    p.simulateMessage({ type: "done", runId, exitCode: 0 });

    const r = await result;
    expect(new TextDecoder().decode(r.stdout)).toBe("hello\n");
    expect(new TextDecoder().decode(r.stderr)).toBe("warn\n");
    expect(r.exitCode).toBe(0);
  });

  it("rejects the result promise when the worker reports a crash", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    const p = createdPorts[0]!;

    p.simulateMessage({ type: "crashed", runId, error: "OOM in WASM" });

    await expect(result).rejects.toThrow("Tool worker crashed: OOM in WASM");
    // Port should have been closed and slot freed.
    expect(p.closed).toBe(true);
  });

  it("frees the worker slot after completion so a second run reuses it", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId: r1, result: res1 } = await pool.run(runOpts());
    const p1 = createdPorts[0]!;
    p1.simulateMessage({ type: "done", runId: r1, exitCode: 0 });
    await res1;

    // Second run — same slot, same port (not closed).
    const { runId: r2, result: res2 } = await pool.run(runOpts());
    expect(createdPorts).toHaveLength(1); // no new port spawned
    const p2 = createdPorts[0]!;
    p2.simulateMessage({ type: "done", runId: r2, exitCode: 0 });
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
      createdPorts
        .find((p) => p.sentMessages.some((m) => (m as { runId: string }).runId === runId))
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

    // Port should have been closed.
    const p = createdPorts[0]!;
    expect(p.closed).toBe(true);
  });

  it("spawns a replacement worker after a timeout", async () => {
    vi.useFakeTimers();
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { result: res1 } = await pool.run(runOpts());
    vi.advanceTimersByTime(5 * 60 * 1000 + 1);
    await res1;

    // After timeout, slot is freed — next run should spawn a new port.
    vi.useRealTimers();
    const { runId: r2, result: res2 } = await pool.run(runOpts());
    expect(createdPorts).toHaveLength(2); // new port spawned
    createdPorts[1]!.simulateMessage({ type: "done", runId: r2, exitCode: 0 });
    await res2;
  });

  it("rejects the pending run and frees the slot when the tool worker sends crashed", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    const p = createdPorts[0]!;

    // Simulate a tool worker crash via the protocol message.
    p.simulateMessage({ type: "crashed", runId, error: "Script error in wash.wasm" });

    await expect(result).rejects.toThrow("Tool worker crashed: Script error in wash.wasm");

    // Port should have been closed.
    expect(p.closed).toBe(true);

    // Slot should be free — next run must succeed without "no free slots".
    const { runId: r2, result: res2 } = await pool.run(runOpts());
    expect(createdPorts).toHaveLength(2); // new port spawned for freed slot
    createdPorts[1]!.simulateMessage({ type: "done", runId: r2, exitCode: 0 });
    await res2;
  });

  it("message after done (no pending run) is silently ignored", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    // Kick off a run and complete it first.
    const { runId, result } = await pool.run(runOpts());
    const p = createdPorts[0]!;
    p.simulateMessage({ type: "done", runId, exitCode: 0 });
    await result;

    // Late message with no pending run. Should not throw.
    expect(() => p.simulateMessage({ type: "done", runId, exitCode: 0 })).not.toThrow();
  });

  it("rejects run() with the spawn error when spawnToolWorker rejects (startup failure fast-path)", async () => {
    // The beforeEach mock sets spawnToolWorker to return a fake port.
    // Override it for this test to reject instead.
    const { spawnToolWorker } = await import("../src/agent/worker-tauri-proxy") as { spawnToolWorker: ReturnType<typeof vi.fn> };
    spawnToolWorker.mockRejectedValueOnce(new Error("tool worker failed to load"));

    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    await expect(pool.run(runOpts())).rejects.toThrow("tool worker failed to load");

    // The slot must have been freed — a subsequent run on a fresh pool succeeds.
    spawnToolWorker.mockResolvedValueOnce(makeFakePort());
    const pool2 = new ToolPool();
    const { runId, result } = await pool2.run(runOpts());
    createdPorts.at(-1)!.simulateMessage({ type: "done", runId, exitCode: 0 });
    await result;
  });
});
