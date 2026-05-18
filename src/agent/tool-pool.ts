import type {
  ToolRunRequest,
  ToolWorkerMessage,
  ToolRunResult,
} from "./tool-pool-protocol";

const POOL_SIZE = 4;
const TIMEOUT_MS = 5 * 60 * 1000;

type PendingRun = {
  runId: string;
  workerSlot: number;
  resolve: (r: ToolRunResult) => void;
  reject: (err: Error) => void;
  stdoutChunks: Uint8Array[];
  stderrChunks: Uint8Array[];
  timeoutHandle: ReturnType<typeof setTimeout>;
};

export class ToolPool {
  private readonly workers: (Worker | null)[] = new Array(POOL_SIZE).fill(null);
  private readonly slotInUse = new Array(POOL_SIZE).fill(false);
  private readonly pending = new Map<string, PendingRun>();
  private nextRunId = 1;

  private spawn(slot: number): Worker {
    const w = new Worker(
      new URL("../tool-worker/entry.ts", import.meta.url),
      { type: "module" },
    );
    w.onmessage = (ev) => this.handleMessage(ev.data as ToolWorkerMessage);
    w.onerror = (ev) =>
      console.error("[ToolPool] worker error:", ev.message);
    this.workers[slot] = w;
    return w;
  }

  private acquireSlot(): number {
    const idx = this.slotInUse.findIndex((b) => !b);
    if (idx < 0) throw new Error("ToolPool: no free slots");
    this.slotInUse[idx] = true;
    if (!this.workers[idx]) this.spawn(idx);
    return idx;
  }

  async run(
    opts: Omit<ToolRunRequest, "type" | "runId">,
  ): Promise<{ runId: string; result: Promise<ToolRunResult> }> {
    const runId = `run-${this.nextRunId++}`;
    const slot = this.acquireSlot();
    const w = this.workers[slot]!;

    const result = new Promise<ToolRunResult>((resolve, reject) => {
      const entry: PendingRun = {
        runId,
        workerSlot: slot,
        resolve,
        reject,
        stdoutChunks: [],
        stderrChunks: [],
        timeoutHandle: setTimeout(
          () => this.killByTimeout(runId),
          TIMEOUT_MS,
        ),
      };
      this.pending.set(runId, entry);
    });

    w.postMessage({ type: "run", runId, ...opts } satisfies ToolRunRequest);
    return { runId, result };
  }

  abort(runId: string): boolean {
    const entry = this.pending.get(runId);
    if (!entry) return false;
    clearTimeout(entry.timeoutHandle);
    const w = this.workers[entry.workerSlot];
    if (w) {
      w.terminate();
      this.workers[entry.workerSlot] = null;
    }
    this.slotInUse[entry.workerSlot] = false;
    entry.resolve({
      stdout: concat(entry.stdoutChunks),
      stderr: concat(entry.stderrChunks),
      exitCode: null,
      killed: "aborted",
    });
    this.pending.delete(runId);
    return true;
  }

  private killByTimeout(runId: string): void {
    const entry = this.pending.get(runId);
    if (!entry) return;
    const w = this.workers[entry.workerSlot];
    if (w) {
      w.terminate();
      this.workers[entry.workerSlot] = null;
    }
    this.slotInUse[entry.workerSlot] = false;
    entry.resolve({
      stdout: concat(entry.stdoutChunks),
      stderr: concat(entry.stderrChunks),
      exitCode: null,
      killed: "timeout",
    });
    this.pending.delete(runId);
  }

  private handleMessage(msg: ToolWorkerMessage): void {
    const entry = this.pending.get(msg.runId);
    if (!entry) return;
    switch (msg.type) {
      case "stdout":
        entry.stdoutChunks.push(msg.chunk);
        break;
      case "stderr":
        entry.stderrChunks.push(msg.chunk);
        break;
      case "done": {
        clearTimeout(entry.timeoutHandle);
        this.slotInUse[entry.workerSlot] = false;
        entry.resolve({
          stdout: concat(entry.stdoutChunks),
          stderr: concat(entry.stderrChunks),
          exitCode: msg.exitCode,
        });
        this.pending.delete(msg.runId);
        break;
      }
      case "crashed": {
        clearTimeout(entry.timeoutHandle);
        // Kill the worker so a clean replacement is spawned on next acquire.
        const w = this.workers[entry.workerSlot];
        if (w) {
          w.terminate();
          this.workers[entry.workerSlot] = null;
        }
        this.slotInUse[entry.workerSlot] = false;
        entry.reject(new Error(`Tool worker crashed: ${msg.error}`));
        this.pending.delete(msg.runId);
        break;
      }
    }
  }
}

function concat(chunks: readonly Uint8Array[]): Uint8Array {
  let total = 0;
  for (const c of chunks) total += c.byteLength;
  const out = new Uint8Array(total);
  let off = 0;
  for (const c of chunks) {
    out.set(c, off);
    off += c.byteLength;
  }
  return out;
}
