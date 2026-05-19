import type {
  ToolRunRequest,
  ToolWorkerMessage,
  ToolRunResult,
} from "./tool-pool-protocol";
// On Android WebView 148, nested workers (workers spawned from inside a worker)
// are rejected regardless of URL type or blob: wrapping. We delegate spawning
// to the main thread via the Tauri proxy, which spawns a page-level Worker and
// returns a MessagePort we can use to communicate with it.
import { spawnToolWorker } from "./worker-tauri-proxy";

const POOL_SIZE = 4;

/**
 * Thrown when a worker's onerror fires while a run is pending.
 * The message comes directly from the ErrorEvent so callers can distinguish
 * worker crashes from normal tool errors.
 */
export class WorkerCrashedError extends Error {
  constructor(message: string) {
    super(`Worker crashed: ${message}`);
    this.name = "WorkerCrashedError";
  }
}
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

// A ToolWorkerPort wraps either a real Worker (unit tests) or a MessagePort
// (production — spawned from the main thread). Both have postMessage and
// onmessage; only Workers have terminate() and onerror.
type ToolWorkerPort = {
  postMessage(msg: unknown): void;
  onmessage: ((ev: { data: unknown }) => void) | null;
  close(): void;
};

export class ToolPool {
  private readonly workers: (ToolWorkerPort | null)[] = new Array(POOL_SIZE).fill(null);
  private readonly slotInUse = new Array(POOL_SIZE).fill(false);
  private readonly pending = new Map<string, PendingRun>();
  private nextRunId = 1;

  private async spawn(slot: number): Promise<ToolWorkerPort> {
    // Delegates to the main thread via the Tauri proxy. On Android WebView 148,
    // nested workers are rejected — only page-level workers succeed. The main
    // thread (src/lib/worker-tauri-host.ts) spawns a real Worker and sends back
    // a MessagePort connected to it. We communicate exclusively through that port.
    console.log("[ToolPool] requesting tool worker spawn for slot", slot);
    const port = await spawnToolWorker();
    port.onmessage = (ev) => this.handleMessage(ev.data as ToolWorkerMessage);
    port.start();
    // NOTE: MessagePort has no onerror. Worker crashes are detected via the
    // { type: "crashed" } protocol message from the tool worker itself.
    this.workers[slot] = {
      postMessage: (msg) => port.postMessage(msg),
      onmessage: null,
      close: () => port.close(),
    };
    return this.workers[slot]!;
  }

  private closeSlot(slot: number): void {
    const w = this.workers[slot];
    if (w) {
      w.close();
      this.workers[slot] = null;
    }
    this.slotInUse[slot] = false;
  }

  private async acquireSlot(): Promise<{ slot: number; worker: ToolWorkerPort }> {
    const idx = this.slotInUse.findIndex((b) => !b);
    if (idx < 0) throw new Error("ToolPool: no free slots");
    this.slotInUse[idx] = true;
    if (!this.workers[idx]) {
      try {
        await this.spawn(idx);
      } catch (err) {
        // Free the slot so subsequent calls can retry — don't leave it stuck.
        this.slotInUse[idx] = false;
        throw err instanceof Error ? err : new Error(String(err));
      }
    }
    return { slot: idx, worker: this.workers[idx]! };
  }

  async run(
    opts: Omit<ToolRunRequest, "type" | "runId">,
  ): Promise<{ runId: string; result: Promise<ToolRunResult> }> {
    const runId = `run-${this.nextRunId++}`;
    const { slot, worker: w } = await this.acquireSlot();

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
    this.closeSlot(entry.workerSlot);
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
    this.closeSlot(entry.workerSlot);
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
        // Close the port so a clean replacement is spawned on next acquire.
        this.closeSlot(entry.workerSlot);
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
