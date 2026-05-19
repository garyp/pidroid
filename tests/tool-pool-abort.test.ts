/**
 * Focused abort tests for ToolPool.
 *
 * Uses the same MessagePort mock strategy as tool-pool.test.ts.
 */

import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import type { ToolWorkerMessage } from "../src/agent/tool-pool-protocol";

// ---------------------------------------------------------------------------
// Fake MessagePort (same shape as tool-pool.test.ts — duplicated intentionally
// so each test file is self-contained and can run in isolation)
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
  vi.doMock("../src/agent/worker-tauri-proxy", () => ({
    spawnToolWorker: vi.fn(async () => makeFakePort()),
  }));
});

afterEach(() => {
  vi.restoreAllMocks();
});

function fakeModule(): WebAssembly.Module {
  return {} as WebAssembly.Module;
}

function runOpts() {
  return {
    module: fakeModule(),
    args: ["wash", "-c", "sleep 60"],
    env: {},
    stdin: new Uint8Array(),
    cwd: "/work",
    preopens: { "/tmp": "memfs" as const, "/work": "tauri" as const },
  };
}

// ---------------------------------------------------------------------------
// Abort-focused tests
// ---------------------------------------------------------------------------

describe("ToolPool.abort", () => {
  it("resolves the run result with killed='aborted' and exitCode=null", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    const aborted = pool.abort(runId);

    expect(aborted).toBe(true);

    const r = await result;
    expect(r.killed).toBe("aborted");
    expect(r.exitCode).toBeNull();
  });

  it("closes the underlying port on abort", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    pool.abort(runId);
    await result;

    expect(createdPorts[0]!.closed).toBe(true);
  });

  it("returns false when aborting an unknown runId", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    expect(pool.abort("run-does-not-exist")).toBe(false);
  });

  it("returns false when aborting an already-completed run", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    createdPorts[0]!.simulateMessage({ type: "done", runId, exitCode: 0 });
    await result;

    expect(pool.abort(runId)).toBe(false);
  });

  it("preserves partial stdout/stderr collected before abort", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    const p = createdPorts[0]!;
    const enc = new TextEncoder();

    // Some output before abort.
    p.simulateMessage({ type: "stdout", runId, chunk: enc.encode("partial") });

    pool.abort(runId);
    const r = await result;

    expect(new TextDecoder().decode(r.stdout)).toBe("partial");
    expect(r.killed).toBe("aborted");
  });

  it("frees the slot after abort so a new run can proceed", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    pool.abort(runId);
    await result;

    // Slot is freed — second run should succeed.
    const { runId: r2, result: res2 } = await pool.run(runOpts());
    expect(r2).toBe("run-2");
    // Spawned a new port because abort closed the old one.
    expect(createdPorts).toHaveLength(2);
    createdPorts[1]!.simulateMessage({ type: "done", runId: r2, exitCode: 0 });
    await res2;
  });
});
