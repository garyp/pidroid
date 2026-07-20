import { describe, expect, it, vi } from "vitest";
import { JsEngineManager, type JsEngineWorkerHandle } from "../src/agent/js-engine/manager";
import type { JsHostApi } from "../src/agent/js-engine/types";

// The default fetchOpen/fetchRead/fetchAbort below are never actually
// exercised by any test using the base makeHost() — the "orphaned-stream
// cleanup" tests further down override all three via makeStreamHost()
// instead. Collapsed to a single not-implemented stub rather than three
// separate always-unused fixtures with fabricated return payloads.
function notImplHostStub(): never {
  throw new Error("makeHost: fetchOpen/fetchRead/fetchAbort stub not implemented — use makeStreamHost()");
}

function makeHost(overrides: Partial<JsHostApi> = {}): JsHostApi {
  return {
    readFile: async () => new Uint8Array(),
    writeFile: async () => undefined,
    readdir: async () => [],
    stat: async () => ({ isDir: false, isFile: false, size: 0 }),
    exists: async () => true,
    mkdir: async () => undefined,
    glob: async () => [],
    fetchOpen: async () => notImplHostStub(),
    fetchRead: async () => notImplHostStub(),
    fetchAbort: async () => notImplHostStub(),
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

  // Orphaned-stream cleanup (residual close-out): a stream the guest opens via
  // fetchOpen but never finishes (EOF) or aborts itself leaks its Rust
  // StreamRegistry entry + read-ahead task. The MANAGER owns cleanup because it
  // relays every host call (so it sees fetchOpen/fetchRead(EOF)/fetchAbort per
  // engine worker) AND it is the only place that observes a hard-kill terminus
  // (watchdog terminate / crash), which skips the engine-worker's own teardown.
  // Attribution is per-entry so one worker's death aborts only ITS streams.
  describe("orphaned-stream cleanup", () => {
    function makeStreamHost(): { host: JsHostApi; aborts: number[]; opened: number[] } {
      const aborts: number[] = [];
      const opened: number[] = [];
      let nextId = 7;
      const host = makeHost({
        fetchOpen: async (req) => {
          const streamId = nextId++;
          opened.push(streamId);
          return {
            streamId, status: 200, statusText: "OK", url: req.url,
            redirected: false, responseType: "basic", headers: [],
          };
        },
        fetchRead: async () => ({ chunk: new Uint8Array(), done: true }),
        fetchAbort: async (id) => { aborts.push(id); },
      });
      return { host, aborts, opened };
    }

    function makeManager(host: JsHostApi) {
      const workers: FakeWorker[] = [];
      const spawn = vi.fn().mockImplementation(async () => {
        const w = makeFakeWorker();
        workers.push(w);
        return w;
      });
      return { manager: new JsEngineManager({ spawn, host, limits: fastLimits() }), workers };
    }

    // Drive a host call through the manager and wait for its js_host_result so the
    // manager has fully dispatched it (and observed its stream-lifecycle effect).
    async function driveHostCall(worker: FakeWorker, callId: number, method: string, args: unknown[]) {
      const before = worker.sent.filter((m) => (m as { kind?: string }).kind === "js_host_result").length;
      worker.emit({ kind: "js_host_call", id: callId, method, args });
      await vi.waitFor(() =>
        expect(
          worker.sent.filter((m) => (m as { kind?: string }).kind === "js_host_result").length,
        ).toBe(before + 1),
      );
    }

    it("(a) aborts a stream the guest opened but never finished when a graceful run ends", async () => {
      const { host, aborts } = makeStreamHost();
      const { manager, workers } = makeManager(host);

      const p = manager.run("agent-1", "…", { timeout: 5000, signal: new AbortController().signal });
      await vi.waitFor(() => expect(workers.length).toBe(1));
      const runId = (workers[0].sent[0] as { id: number }).id;

      // Guest opens a stream (streamId 7) but reads only res.ok/res.status.
      await driveHostCall(workers[0], 1, "fetchOpen", [{ url: "https://x.test/", headers: [], hasBody: false }]);

      // Graceful terminus — the manager must abort the orphaned stream.
      workers[0].emit({ kind: "js_result", id: runId, stdout: "", stderr: "", returnValue: "1" });
      await p;
      expect(aborts).toEqual([7]);
    });

    it("(b) does not re-abort a fully-consumed (EOF) stream when the run ends", async () => {
      const { host, aborts } = makeStreamHost();
      const { manager, workers } = makeManager(host);

      const p = manager.run("agent-1", "…", { timeout: 5000, signal: new AbortController().signal });
      await vi.waitFor(() => expect(workers.length).toBe(1));
      const runId = (workers[0].sent[0] as { id: number }).id;

      await driveHostCall(workers[0], 1, "fetchOpen", [{ url: "https://x.test/", headers: [], hasBody: false }]);
      // fetchRead returns done:true (EOF) → the stream leaves the open set.
      await driveHostCall(workers[0], 2, "fetchRead", [7]);

      workers[0].emit({ kind: "js_result", id: runId, stdout: "", stderr: "", returnValue: "1" });
      await p;
      // Nothing orphaned → no redundant fetchAbort.
      expect(aborts).toEqual([]);
    });

    it("(c) aborts an open stream when the watchdog hard-kills a wedged worker (the residual)", async () => {
      const { host, aborts } = makeStreamHost();
      const { manager, workers } = makeManager(host);

      const p = manager.run("agent-1", "fetch(); while(true){}", { timeout: 50, signal: new AbortController().signal });
      await vi.waitFor(() => expect(workers.length).toBe(1));

      await driveHostCall(workers[0], 1, "fetchOpen", [{ url: "https://x.test/", headers: [], hasBody: false }]);

      // Worker wedges: never posts js_result. The watchdog (timeout 50 + grace 30)
      // hard-terminates it — the engine-worker teardown never runs, so ONLY the
      // manager can abort the orphaned stream.
      const result = await p;
      expect(result.error).toBeDefined();
      expect(workers[0].terminate).toHaveBeenCalledOnce();
      expect(aborts).toEqual([7]);
    });

    it("(c') aborts an open stream when the worker crashes", async () => {
      const { host, aborts } = makeStreamHost();
      const { manager, workers } = makeManager(host);

      const p = manager.run("agent-1", "…", { timeout: 60_000, signal: new AbortController().signal });
      await vi.waitFor(() => expect(workers.length).toBe(1));

      await driveHostCall(workers[0], 1, "fetchOpen", [{ url: "https://x.test/", headers: [], hasBody: false }]);

      workers[0].emit({ type: "crashed", error: "wasm trap" });
      const result = await p;
      expect(result.error).toContain("crashed");
      expect(aborts).toEqual([7]);
    });

    it("attributes streams per-entry: one worker's death does not abort another worker's stream", async () => {
      const { host, aborts } = makeStreamHost();
      const { manager, workers } = makeManager(host);

      const p1 = manager.run("agent-1", "…", { timeout: 60_000, signal: new AbortController().signal });
      const p2 = manager.run("agent-2", "…", { timeout: 60_000, signal: new AbortController().signal });
      await vi.waitFor(() => expect(workers.length).toBe(2));

      // agent-1 opens stream 7; agent-2 opens stream 8.
      await driveHostCall(workers[0], 1, "fetchOpen", [{ url: "https://x.test/a", headers: [], hasBody: false }]);
      await driveHostCall(workers[1], 1, "fetchOpen", [{ url: "https://x.test/b", headers: [], hasBody: false }]);

      // Crash ONLY agent-1's worker — only its stream (7) must be aborted.
      workers[0].emit({ type: "crashed", error: "boom" });
      await p1;
      expect(aborts).toEqual([7]);

      // agent-2 finishes gracefully, leaving stream 8 orphaned → aborted now.
      const run2Id = (workers[1].sent[0] as { id: number }).id;
      workers[1].emit({ kind: "js_result", id: run2Id, stdout: "", stderr: "", returnValue: "1" });
      await p2;
      expect(aborts).toEqual([7, 8]);
    });

    it("does not double-abort across two termini for the same entry", async () => {
      const { host, aborts } = makeStreamHost();
      const { manager, workers } = makeManager(host);

      const p = manager.run("agent-1", "…", { timeout: 5000, signal: new AbortController().signal });
      await vi.waitFor(() => expect(workers.length).toBe(1));
      const runId = (workers[0].sent[0] as { id: number }).id;

      await driveHostCall(workers[0], 1, "fetchOpen", [{ url: "https://x.test/", headers: [], hasBody: false }]);

      // Graceful terminus aborts stream 7 and clears the set.
      workers[0].emit({ kind: "js_result", id: runId, stdout: "", stderr: "", returnValue: "1" });
      await p;
      expect(aborts).toEqual([7]);

      // Idle teardown later drops the worker — the set is already cleared, so no
      // second abort of stream 7.
      await vi.waitFor(() => expect(workers[0].terminate).toHaveBeenCalledOnce(), { timeout: 2000 });
      expect(aborts).toEqual([7]);
    });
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
