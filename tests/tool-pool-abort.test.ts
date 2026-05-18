/**
 * Focused abort tests for ToolPool.
 *
 * Uses the same Worker mock strategy as tool-pool.test.ts.
 */

import { describe, expect, it, beforeEach, afterEach } from "vitest";
import type { ToolWorkerMessage } from "../src/agent/tool-pool-protocol";

// ---------------------------------------------------------------------------
// Fake Worker (same shape as tool-pool.test.ts — duplicated intentionally so
// each test file is self-contained and can run in isolation)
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
      createdWorkers.push(this as unknown as FakeWorkerInstance);
    }

    postMessage(data: unknown) {
      this.sentMessages.push(data);
    }

    terminate() {
      this.terminated = true;
    }

    simulateMessage(msg: ToolWorkerMessage) {
      this.onmessage?.({ data: msg });
    }
  } as unknown as typeof Worker;
}

let originalWorker: typeof Worker | undefined;

beforeEach(() => {
  createdWorkers = [];
  originalWorker = globalThis.Worker;
  globalThis.Worker = makeFakeWorkerClass();
});

afterEach(() => {
  if (originalWorker !== undefined) {
    globalThis.Worker = originalWorker;
  }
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

  it("terminates the underlying worker on abort", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    pool.abort(runId);
    await result;

    expect(createdWorkers[0]!.terminated).toBe(true);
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
    createdWorkers[0]!.simulateMessage({ type: "done", runId, exitCode: 0 });
    await result;

    expect(pool.abort(runId)).toBe(false);
  });

  it("preserves partial stdout/stderr collected before abort", async () => {
    const { ToolPool } = await import("../src/agent/tool-pool");
    const pool = new ToolPool();

    const { runId, result } = await pool.run(runOpts());
    const w = createdWorkers[0]!;
    const enc = new TextEncoder();

    // Some output before abort.
    w.simulateMessage({ type: "stdout", runId, chunk: enc.encode("partial") });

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
    // Spawned a new worker because abort terminated the old one.
    expect(createdWorkers).toHaveLength(2);
    createdWorkers[1]!.simulateMessage({ type: "done", runId: r2, exitCode: 0 });
    await res2;
  });
});
