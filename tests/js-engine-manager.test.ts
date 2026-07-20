import { describe, expect, it, vi } from "vitest";
import { JsEngineManager, type JsEngineWorkerHandle } from "../src/agent/js-engine/manager";
import type { JsHostApi } from "../src/agent/js-engine/types";

function makeHost(overrides: Partial<JsHostApi> = {}): JsHostApi {
  return {
    readFile: async () => new Uint8Array(),
    writeFile: async () => undefined,
    readdir: async () => [],
    stat: async () => ({ isDir: false, isFile: false, size: 0 }),
    exists: async () => true,
    mkdir: async () => undefined,
    glob: async () => [],
    fetch: async () => ({
      meta: { status: 200, statusText: "OK", url: "unused", headers: [], truncated: false, responseType: "basic" },
      body: new Uint8Array(),
    }),
    fetchOpen: async () => ({
      streamId: 1, status: 200, statusText: "OK", url: "unused",
      redirected: false, responseType: "basic", headers: [],
    }),
    fetchRead: async () => ({ chunk: new Uint8Array(), done: true }),
    fetchAbort: async () => undefined,
    ...overrides,
  };
}

interface FakeWorker extends JsEngineWorkerHandle {
  sent: unknown[];
  terminate: ReturnType<typeof vi.fn>;
  emit(data: unknown): void;
}

function makeFakeWorker(): FakeWorker {
  const sent: unknown[] = [];
  const worker: FakeWorker = {
    sent,
    onmessage: null,
    postMessage: (m) => sent.push(m),
    terminate: vi.fn(),
    emit(data) {
      worker.onmessage?.({ data });
    },
  };
  return worker;
}

function fastLimits() {
  return { watchdogGraceMs: 30, abortTerminateFallbackMs: 30, idleTeardownMs: 40 };
}

describe("JsEngineManager", () => {
  it("lazily spawns exactly one worker per agentKey, reused across runs", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const p1 = manager.run("agent-1", "return 1;", { timeout: 1000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(1));
    workers[0].emit({ kind: "js_result", id: (workers[0].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "1" });
    await expect(p1).resolves.toEqual({ stdout: "", stderr: "", returnValue: "1", error: undefined });

    const p2 = manager.run("agent-1", "return 2;", { timeout: 1000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers[0].sent.length).toBeGreaterThan(1));
    workers[0].emit({ kind: "js_result", id: (workers[0].sent[1] as { id: number }).id, stdout: "", stderr: "", returnValue: "2" });
    await expect(p2).resolves.toEqual({ stdout: "", stderr: "", returnValue: "2", error: undefined });

    expect(spawn).toHaveBeenCalledTimes(1);
  });

  it("spawns a second worker for a second agentKey", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const p1 = manager.run("agent-1", "return 1;", { timeout: 1000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(1));
    const p2 = manager.run("agent-2", "return 2;", { timeout: 1000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(2));

    workers[0].emit({ kind: "js_result", id: (workers[0].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "1" });
    workers[1].emit({ kind: "js_result", id: (workers[1].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "2" });
    await expect(p1).resolves.toEqual({ stdout: "", stderr: "", returnValue: "1", error: undefined });
    await expect(p2).resolves.toEqual({ stdout: "", stderr: "", returnValue: "2", error: undefined });
    expect(spawn).toHaveBeenCalledTimes(2);
  });

  it("caps concurrent workers at maxWorkers; a third agentKey queues FIFO until a slot frees", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({
      spawn,
      host: makeHost(),
      limits: { ...fastLimits(), maxWorkers: 2 },
    });

    const p1 = manager.run("agent-1", "return 1;", { timeout: 5000, signal: new AbortController().signal });
    const p2 = manager.run("agent-2", "return 2;", { timeout: 5000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(2));

    // Third agentKey should NOT spawn yet — cap reached, queued FIFO.
    const p3 = manager.run("agent-3", "return 3;", { timeout: 5000, signal: new AbortController().signal });
    await new Promise((r) => setTimeout(r, 20));
    expect(workers.length).toBe(2);

    // Free agent-1's slot by letting its run complete and idle-teardown fire.
    workers[0].emit({ kind: "js_result", id: (workers[0].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "1" });
    await expect(p1).resolves.toEqual({ stdout: "", stderr: "", returnValue: "1", error: undefined });

    // Idle teardown (40ms) releases the semaphore permit agent-3 is waiting on.
    await vi.waitFor(() => expect(workers.length).toBe(3), { timeout: 2000 });
    workers[2].emit({ kind: "js_result", id: (workers[2].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "3" });
    await expect(p3).resolves.toEqual({ stdout: "", stderr: "", returnValue: "3", error: undefined });

    workers[1].emit({ kind: "js_result", id: (workers[1].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "2" });
    await expect(p2).resolves.toEqual({ stdout: "", stderr: "", returnValue: "2", error: undefined });
  });

  it("SC2: watchdog fires on a silent worker — terminate + next run respawns", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const p1 = manager.run("agent-1", "while(true){}", { timeout: 50, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(1));
    // Worker never replies — watchdog (timeout 50 + grace 30) must fire.
    const result = await p1;
    expect(result.error).toBeDefined();
    expect(workers[0].terminate).toHaveBeenCalledOnce();

    // Next run for the same agentKey respawns a fresh worker.
    const p2 = manager.run("agent-1", "return 2;", { timeout: 1000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(2));
    workers[1].emit({ kind: "js_result", id: (workers[1].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "2" });
    await expect(p2).resolves.toEqual({ stdout: "", stderr: "", returnValue: "2", error: undefined });
  });

  it("SC3: abort settles a run whose host call never resolves", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const controller = new AbortController();
    const p1 = manager.run("agent-1", "await fs.readFile('/a');", {
      timeout: 60_000,
      signal: controller.signal,
    });
    await vi.waitFor(() => expect(workers.length).toBe(1));

    // Simulate the guest suspended on a host call that we (the test) never answer.
    workers[0].emit({ kind: "js_host_call", id: 1, method: "readFile", args: ["/a"] });
    await vi.waitFor(() => expect(workers[0].sent.some((m) => (m as { kind?: string }).kind === "js_host_result")).toBe(true));

    controller.abort();
    // js_abort message must be sent immediately.
    await vi.waitFor(() =>
      expect(workers[0].sent.some((m) => (m as { kind?: string }).kind === "js_abort")).toBe(true),
    );
    // The engine never replies (still "suspended") — the terminate fallback must settle the run.
    const result = await p1;
    expect(result.error).toBeDefined();
    expect(workers[0].terminate).toHaveBeenCalledOnce();
  });

  it("a worker crash message rejects (settles with error) the in-flight run and drops the agent", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const p1 = manager.run("agent-1", "return 1;", { timeout: 60_000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(1));

    workers[0].emit({ type: "crashed", error: "wasm trap" });
    const result = await p1;
    expect(result.error).toContain("crashed");
    expect(result.error).toContain("wasm trap");

    // Next run respawns since the crashed agent entry was dropped.
    const p2 = manager.run("agent-1", "return 2;", { timeout: 1000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(2));
    workers[1].emit({ kind: "js_result", id: (workers[1].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "2" });
    await expect(p2).resolves.toEqual({ stdout: "", stderr: "", returnValue: "2", error: undefined });
  });

  it("idle teardown terminates an unused worker and a later run respawns", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const p1 = manager.run("agent-1", "return 1;", { timeout: 1000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(1));
    workers[0].emit({ kind: "js_result", id: (workers[0].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "1" });
    await expect(p1).resolves.toEqual({ stdout: "", stderr: "", returnValue: "1", error: undefined });

    await vi.waitFor(() => expect(workers[0].terminate).toHaveBeenCalledOnce(), { timeout: 2000 });

    const p2 = manager.run("agent-1", "return 2;", { timeout: 1000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(2));
    workers[1].emit({ kind: "js_result", id: (workers[1].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "2" });
    await expect(p2).resolves.toEqual({ stdout: "", stderr: "", returnValue: "2", error: undefined });
  });

  it("fulfills a js_host_call via the injected JsHostApi and posts js_host_result", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const host = makeHost({ readFile: async (path) => new TextEncoder().encode(`contents:${path}`) });
    const manager = new JsEngineManager({ spawn, host, limits: fastLimits() });

    const p1 = manager.run("agent-1", "return await fs.readFile('/a');", {
      timeout: 5000,
      signal: new AbortController().signal,
    });
    await vi.waitFor(() => expect(workers.length).toBe(1));
    const runId = (workers[0].sent[0] as { id: number }).id;

    workers[0].emit({ kind: "js_host_call", id: 42, method: "readFile", args: ["/a"] });
    await vi.waitFor(() =>
      expect(workers[0].sent.some((m) => (m as { kind?: string }).kind === "js_host_result")).toBe(true),
    );
    const hostResult = workers[0].sent.find((m) => (m as { kind?: string }).kind === "js_host_result") as {
      id: number;
      value?: unknown;
    };
    expect(hostResult).toEqual({
      kind: "js_host_result",
      id: 42,
      value: new TextEncoder().encode("contents:/a"),
    });

    workers[0].emit({ kind: "js_result", id: runId, stdout: "", stderr: "", returnValue: JSON.stringify("contents:/a") });
    await expect(p1).resolves.toEqual({ stdout: "", stderr: "", returnValue: JSON.stringify("contents:/a"), error: undefined });
  });

  it("accumulates js_stream deltas and hands the caller full snapshots via onOutput", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const snapshots: Array<{ stdout: string; stderr: string }> = [];
    const p1 = manager.run("agent-1", "…", {
      timeout: 5000,
      signal: new AbortController().signal,
      onOutput: (s) => snapshots.push(s),
    });
    await vi.waitFor(() => expect(workers.length).toBe(1));
    const runId = (workers[0].sent[0] as { id: number }).id;

    workers[0].emit({ kind: "js_stream", id: runId, stdout: "one\n", stderr: "" });
    workers[0].emit({ kind: "js_stream", id: runId, stdout: "two\n", stderr: "err\n" });
    workers[0].emit({
      kind: "js_result",
      id: runId,
      stdout: "one\ntwo\n",
      stderr: "err\n",
      returnValue: "3",
    });

    await expect(p1).resolves.toEqual({
      stdout: "one\ntwo\n",
      stderr: "err\n",
      returnValue: "3",
      error: undefined,
    });
    // Each snapshot is the FULL running total, not the raw delta.
    expect(snapshots).toEqual([
      { stdout: "one\n", stderr: "" },
      { stdout: "one\ntwo\n", stderr: "err\n" },
    ]);
  });

  it("preserves output streamed before the watchdog kills a run", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const p1 = manager.run("agent-1", "console.log('progress'); while(true){}", {
      timeout: 50,
      signal: new AbortController().signal,
    });
    await vi.waitFor(() => expect(workers.length).toBe(1));
    const runId = (workers[0].sent[0] as { id: number }).id;

    // The engine streamed some output, then wedged (never posts js_result).
    workers[0].emit({ kind: "js_stream", id: runId, stdout: "progress\n", stderr: "" });

    const result = await p1;
    expect(result.error).toBeDefined();
    // The streamed progress survives the kill instead of being discarded.
    expect(result.stdout).toBe("progress\n");
  });

  it("notes in-flight host calls in the settled error when the watchdog kills a run mid-dispatch", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    // writeFile never resolves — simulates a Tauri invoke still in flight
    // when the watchdog fires.
    let resolveWrite: (() => void) | undefined;
    const host = makeHost({
      writeFile: () =>
        new Promise<void>((resolve) => {
          resolveWrite = resolve;
        }),
    });
    const manager = new JsEngineManager({ spawn, host, limits: fastLimits() });

    const p1 = manager.run("agent-1", "await fs.writeFile('/a', 'x');", {
      timeout: 50,
      signal: new AbortController().signal,
    });
    await vi.waitFor(() => expect(workers.length).toBe(1));

    workers[0].emit({ kind: "js_host_call", id: 1, method: "writeFile", args: ["/a", "x"] });
    // The engine never replies to js_run — watchdog fires while the write is
    // still pending (resolveWrite has not been called).
    const result = await p1;
    expect(result.error).toBeDefined();
    expect(result.error).toContain("host call");
    expect(result.error).toContain("still in flight");

    // The write "completes" after the kill — must not throw (postMessage to
    // a terminated worker is caught) even though nothing is listening.
    resolveWrite?.();
    await new Promise((r) => setTimeout(r, 10));
  });

  it("serializes overlapping run() calls for the same agentKey (defensive, asyncify constraint)", async () => {
    const workers: FakeWorker[] = [];
    const spawn = vi.fn().mockImplementation(async () => {
      const w = makeFakeWorker();
      workers.push(w);
      return w;
    });
    const manager = new JsEngineManager({ spawn, host: makeHost(), limits: fastLimits() });

    const p1 = manager.run("agent-1", "return 1;", { timeout: 5000, signal: new AbortController().signal });
    const p2 = manager.run("agent-1", "return 2;", { timeout: 5000, signal: new AbortController().signal });
    await vi.waitFor(() => expect(workers.length).toBe(1));

    // Only the first run's js_run message should have been sent so far.
    await new Promise((r) => setTimeout(r, 10));
    expect(workers[0].sent.filter((m) => (m as { kind?: string }).kind === "js_run").length).toBe(1);

    workers[0].emit({ kind: "js_result", id: (workers[0].sent[0] as { id: number }).id, stdout: "", stderr: "", returnValue: "1" });
    await expect(p1).resolves.toEqual({ stdout: "", stderr: "", returnValue: "1", error: undefined });

    await vi.waitFor(() =>
      expect(workers[0].sent.filter((m) => (m as { kind?: string }).kind === "js_run").length).toBe(2),
    );
    const secondRunId = (workers[0].sent[1] as { id: number }).id;
    workers[0].emit({ kind: "js_result", id: secondRunId, stdout: "", stderr: "", returnValue: "2" });
    await expect(p2).resolves.toEqual({ stdout: "", stderr: "", returnValue: "2", error: undefined });
  });
});
