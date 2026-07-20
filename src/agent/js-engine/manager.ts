// JsEngineManager — worker-per-agent ownership with a global cap. Spec
// §2.4: lazy spawn per agentKey, idle teardown, a semaphore bounding total
// live workers, a per-run watchdog (timeout + grace) as the guaranteed kill
// for a wedged engine, abort (message + short terminate fallback), and
// defensive per-worker serialization (asyncify permits one suspended
// execution per WASM instance).
//
// `run()` never rejects: infra failures (watchdog timeout, worker crash) are
// reported the same way a guest-level error is — as a JsExecResult with
// `error` set — so callers (js-tool.ts) have one uniform contract.
import {
  IDLE_TEARDOWN_MS,
  MAX_ENGINE_WORKERS,
  WATCHDOG_GRACE_MS,
  ABORT_TERMINATE_FALLBACK_MS,
  parseJsEngineWireMessage,
  type JsExecResult,
  type JsFetchOpenMeta,
  type JsFetchReadResult,
  type JsHostApi,
} from "./types";

/** What the manager needs from a spawned engine worker — a port plus a hard kill. */
export interface JsEngineWorkerHandle {
  postMessage(message: unknown): void;
  onmessage: ((ev: { data: unknown }) => void) | null;
  terminate(): void;
}

export type SpawnEngineWorker = () => Promise<JsEngineWorkerHandle>;

export interface JsEngineManagerOptions {
  spawn: SpawnEngineWorker;
  host: JsHostApi;
  /** Test-only overrides; production uses the constants from ./types. */
  limits?: Partial<{
    maxWorkers: number;
    watchdogGraceMs: number;
    abortTerminateFallbackMs: number;
    idleTeardownMs: number;
  }>;
}

/** Live output snapshot handed to a run's onOutput hook (full accumulated text). */
export interface JsOutputSnapshot {
  stdout: string;
  stderr: string;
}

interface PendingRun {
  id: number;
  resolve: (result: JsExecResult) => void;
  watchdogTimer: ReturnType<typeof setTimeout>;
  abortTerminateTimer?: ReturnType<typeof setTimeout>;
  onAbort?: () => void;
  signal: AbortSignal;
  /** Optional live-output hook, called with the full accumulated snapshot on each js_stream. */
  onOutput?: (snapshot: JsOutputSnapshot) => void;
  /** Accumulated stdout/stderr from js_stream deltas — also used to preserve output if the run is killed. */
  stdoutAccum: string;
  stderrAccum: string;
}

interface AgentEntry {
  handle: JsEngineWorkerHandle;
  pending: PendingRun | undefined;
  idleTimer: ReturnType<typeof setTimeout> | undefined;
  /** Defensive per-worker serialization: chains overlapping run() calls for the same agentKey. */
  chain: Promise<void>;
  /**
   * Host-call dispatches (e.g. an fs write) that have been sent to `this.host`
   * but haven't resolved yet. A kill (watchdog/abort/crash) settles the run
   * immediately without waiting for these — the underlying host call (a real
   * Tauri invoke) can't be cancelled and keeps running regardless. Tracked so
   * the settled error can say so, instead of silently implying nothing
   * happened while a write is still landing.
   */
  inFlightHostCalls: Set<Promise<unknown>>;
  /**
   * Stream ids this worker has OPEN — a fetchOpen the guest hasn't finished
   * (EOF) or aborted itself. The manager relays every host call, so it observes
   * fetchOpen (adds the returned streamId), fetchRead-at-EOF (removes it), and
   * fetchAbort (removes it) per worker. On ANY run terminus — graceful
   * (js_result) or abnormal (crash / watchdog hard-kill / abort-terminate) —
   * whatever remains here is the orphaned set, aborted so the Rust
   * StreamRegistry entry + read-ahead task don't leak for the worker's lifetime.
   * Owned by the manager (not the engine worker) precisely because a hard-kill
   * terminates the engine worker outright, skipping its own teardown. Per-entry
   * so one worker's death aborts only ITS streams, never a healthy concurrent
   * worker's.
   */
  openStreamIds: Set<number>;
}

class Semaphore {
  private available: number;
  private readonly queue: Array<() => void> = [];

  constructor(size: number) {
    this.available = size;
  }

  acquire(): Promise<void> {
    if (this.available > 0) {
      this.available--;
      return Promise.resolve();
    }
    return new Promise<void>((resolve) => this.queue.push(resolve));
  }

  release(): void {
    const next = this.queue.shift();
    if (next) {
      next();
    } else {
      this.available++;
    }
  }
}

let runIdCounter = 1;

export class JsEngineManager {
  private readonly spawn: SpawnEngineWorker;
  private readonly host: JsHostApi;
  private readonly maxWorkers: number;
  private readonly watchdogGraceMs: number;
  private readonly abortTerminateFallbackMs: number;
  private readonly idleTeardownMs: number;

  private readonly agents = new Map<string, AgentEntry>();
  // In-flight spawns, keyed by agentKey — makes getOrCreateEntry atomic so two
  // overlapping run() calls for the same *new* agentKey share one spawn
  // instead of racing (both seeing `agents.get(agentKey)` as undefined and
  // each spawning their own worker).
  private readonly creating = new Map<string, Promise<AgentEntry>>();
  private readonly semaphore: Semaphore;

  constructor(opts: JsEngineManagerOptions) {
    this.spawn = opts.spawn;
    this.host = opts.host;
    this.maxWorkers = opts.limits?.maxWorkers ?? MAX_ENGINE_WORKERS;
    this.watchdogGraceMs = opts.limits?.watchdogGraceMs ?? WATCHDOG_GRACE_MS;
    this.abortTerminateFallbackMs = opts.limits?.abortTerminateFallbackMs ?? ABORT_TERMINATE_FALLBACK_MS;
    this.idleTeardownMs = opts.limits?.idleTeardownMs ?? IDLE_TEARDOWN_MS;
    this.semaphore = new Semaphore(this.maxWorkers);
  }

  async run(
    agentKey: string,
    code: string,
    opts: { timeout: number; signal: AbortSignal; onOutput?: (snapshot: JsOutputSnapshot) => void },
  ): Promise<JsExecResult> {
    const entry = await this.getOrCreateEntry(agentKey);
    // Serialize per agent: chain onto the previous run's completion so two
    // overlapping calls for the same agentKey never race on `entry.pending`.
    const runAfterPrevious = entry.chain.then(() => this.runOnEntry(agentKey, entry, code, opts));
    entry.chain = runAfterPrevious.then(
      () => undefined,
      () => undefined,
    );
    return runAfterPrevious;
  }

  private getOrCreateEntry(agentKey: string): Promise<AgentEntry> {
    const existing = this.agents.get(agentKey);
    if (existing) {
      this.clearIdleTimer(existing);
      return Promise.resolve(existing);
    }
    const inFlight = this.creating.get(agentKey);
    if (inFlight) return inFlight;

    const createPromise = (async (): Promise<AgentEntry> => {
      await this.semaphore.acquire();
      let handle: JsEngineWorkerHandle;
      try {
        handle = await this.spawn();
      } catch (err) {
        this.semaphore.release();
        this.creating.delete(agentKey);
        throw err;
      }
      const entry: AgentEntry = {
        handle,
        pending: undefined,
        idleTimer: undefined,
        chain: Promise.resolve(),
        inFlightHostCalls: new Set(),
        openStreamIds: new Set(),
      };
      handle.onmessage = (ev) => this.handlePortMessage(agentKey, entry, ev.data);
      this.agents.set(agentKey, entry);
      this.creating.delete(agentKey);
      return entry;
    })();
    this.creating.set(agentKey, createPromise);
    return createPromise;
  }

  private handlePortMessage(agentKey: string, entry: AgentEntry, data: unknown): void {
    // Untagged { type: "crashed" } — the worker-tauri-host late-crash relay
    // (see worker-tauri-host.ts's spawn_js_engine_worker case). Not part of
    // the js-engine wire protocol (SC8's four messages + abort), so
    // parseJsEngineWireMessage correctly ignores it — check it first.
    if (
      typeof data === "object" &&
      data !== null &&
      (data as { type?: unknown }).type === "crashed"
    ) {
      const error = String((data as { error?: unknown }).error ?? "engine worker crashed");
      const inFlight = entry.inFlightHostCalls.size;
      const pending = entry.pending;
      this.dropAgent(agentKey, entry);
      if (pending) {
        this.settleRun(pending, {
          stdout: pending.stdoutAccum,
          stderr: pending.stderrAccum,
          error: `engine worker crashed: ${error}${this.inFlightSuffix(inFlight)}`,
        });
      }
      return;
    }

    const msg = parseJsEngineWireMessage(data);
    if (!msg) return;

    switch (msg.kind) {
      case "js_result": {
        if (!entry.pending || entry.pending.id !== msg.id) return;
        this.settleRun(entry.pending, {
          stdout: msg.stdout,
          stderr: msg.stderr,
          returnValue: msg.returnValue,
          error: msg.error,
        });
        entry.pending = undefined;
        // Graceful terminus: abort any stream the guest opened but never
        // finished (EOF) or aborted itself. The engine worker survives for
        // reuse here (idle teardown, not dropAgent), so this is the ONLY place
        // a graceful run's orphaned streams get cleaned up.
        //
        // NOTE: this does not guarantee EVERY orphaned stream is caught the
        // instant this run ends. A fire-and-forget fetchOpen/fetchRead/
        // fetchAbort issued right as the guest script returns can still be
        // mid-flight past the engine's own bounded host-call drain grace
        // period (the awaited-call ordering guarantee doesn't extend past
        // that grace window) — trackStreamLifecycle only updates
        // openStreamIds once that call actually resolves, which may be after
        // this js_result was posted. Such a stream is simply not in the set
        // yet at this terminus; it self-heals at the entry's NEXT terminus
        // (idle teardown, or the next graceful/abnormal end), not left as a
        // permanent leak.
        this.abortEntryStreams(entry);
        this.scheduleIdleTeardown(agentKey, entry);
        return;
      }
      case "js_stream": {
        if (!entry.pending || entry.pending.id !== msg.id) return;
        entry.pending.stdoutAccum += msg.stdout;
        entry.pending.stderrAccum += msg.stderr;
        // Hand the caller the full accumulated snapshot (not the delta) so it
        // can render live output without tracking its own running total.
        entry.pending.onOutput?.({
          stdout: entry.pending.stdoutAccum,
          stderr: entry.pending.stderrAccum,
        });
        return;
      }
      case "js_host_call": {
        this.fulfillHostCall(entry, msg.id, msg.method, msg.args);
        return;
      }
      default:
        return;
    }
  }

  private fulfillHostCall(entry: AgentEntry, id: number, method: string, args: unknown[]): void {
    const dispatch = async (): Promise<{ value?: unknown; error?: string }> => {
      try {
        const fn = this.host[method as keyof JsHostApi] as
          | ((...a: unknown[]) => Promise<unknown>)
          | undefined;
        if (!fn) return { error: `unknown host method: ${method}` };
        const value = await fn(...args);
        this.trackStreamLifecycle(entry, method, args, value);
        return { value };
      } catch (err) {
        return { error: err instanceof Error ? err.message : String(err) };
      }
    };
    // Tracked in entry.inFlightHostCalls so a kill that lands before this
    // settles can say so in the reported error, rather than silently
    // implying the host call (e.g. a write) never took effect.
    const call: Promise<void> = dispatch().then((result) => {
      try {
        entry.handle.postMessage({ kind: "js_host_result", id, ...result });
      } catch {
        // Worker may already be terminated (run was killed/aborted while
        // this call was in flight) — the underlying host call already ran
        // to completion regardless; nothing to deliver the result to.
      }
    });
    entry.inFlightHostCalls.add(call);
    void call.finally(() => entry.inFlightHostCalls.delete(call));
  }

  /**
   * Observe a just-resolved host call to keep `entry.openStreamIds` current:
   * fetchOpen success adds its returned streamId; a fetchRead that returns
   * done:true (EOF) removes it; any fetchAbort removes it. Called after the host
   * fn resolves but BEFORE the js_host_result is posted back — so the set is
   * accurate before the guest can proceed to a graceful terminus (js_result).
   * Robust to unexpected arg/result shapes (only acts on numeric streamIds).
   */
  private trackStreamLifecycle(entry: AgentEntry, method: string, args: unknown[], value: unknown): void {
    if (method === "fetchOpen") {
      const streamId = (value as JsFetchOpenMeta | undefined)?.streamId;
      if (typeof streamId === "number") entry.openStreamIds.add(streamId);
    } else if (method === "fetchRead") {
      const streamId = args[0];
      const done = (value as JsFetchReadResult | undefined)?.done === true;
      if (typeof streamId === "number" && done) entry.openStreamIds.delete(streamId);
    } else if (method === "fetchAbort") {
      const streamId = args[0];
      if (typeof streamId === "number") entry.openStreamIds.delete(streamId);
    }
  }

  /**
   * Best-effort abort of every stream still open for this entry, on ANY run
   * terminus. Clears the set first, so a later terminus for the same entry
   * (e.g. idle teardown after a graceful js_result already cleaned up) can't
   * double-abort. Each fetchAbort is fire-and-forget against `this.host` (the
   * agent-worker-side API, unaffected by the engine worker being terminated);
   * Rust `abort_stream` is idempotent, so a redundant abort racing a guest's
   * own just-issued abort is harmless. MUST NOT throw out of a terminus handler
   * and MUST NOT block teardown — errors are swallowed and nothing is awaited.
   */
  private abortEntryStreams(entry: AgentEntry): void {
    if (entry.openStreamIds.size === 0) return;
    const ids = [...entry.openStreamIds];
    entry.openStreamIds.clear();
    for (const id of ids) {
      try {
        void Promise.resolve(this.host.fetchAbort(id)).catch(() => {});
      } catch {
        // Synchronous throw from a host impl/mock — swallow; teardown must not throw.
      }
    }
  }

  private inFlightSuffix(count: number): string {
    if (count === 0) return "";
    return ` (${count} host call${count === 1 ? "" : "s"} were still in flight and may still take effect)`;
  }

  private runOnEntry(
    agentKey: string,
    entry: AgentEntry,
    code: string,
    opts: { timeout: number; signal: AbortSignal; onOutput?: (snapshot: JsOutputSnapshot) => void },
  ): Promise<JsExecResult> {
    this.clearIdleTimer(entry);
    const id = runIdCounter++;

    return new Promise<JsExecResult>((resolve) => {
      const watchdogTimer = setTimeout(() => {
        this.killWedgedWorker(agentKey, entry, "execution exceeded the timeout and the engine did not respond");
      }, opts.timeout + this.watchdogGraceMs);

      const pending: PendingRun = {
        id,
        resolve,
        watchdogTimer,
        signal: opts.signal,
        onOutput: opts.onOutput,
        stdoutAccum: "",
        stderrAccum: "",
      };

      if (opts.signal.aborted) {
        this.beginAbort(agentKey, entry, pending);
      } else {
        const onAbort = (): void => this.beginAbort(agentKey, entry, pending);
        pending.onAbort = onAbort;
        opts.signal.addEventListener("abort", onAbort, { once: true });
      }

      entry.pending = pending;
      entry.handle.postMessage({ kind: "js_run", id, code, timeout: opts.timeout });
    });
  }

  private beginAbort(agentKey: string, entry: AgentEntry, pending: PendingRun): void {
    if (entry.pending !== pending) return; // already settled
    entry.handle.postMessage({ kind: "js_abort", id: pending.id });
    pending.abortTerminateTimer ??= setTimeout(() => {
      this.killWedgedWorker(agentKey, entry, "execution aborted");
    }, this.abortTerminateFallbackMs);
  }

  private killWedgedWorker(agentKey: string, entry: AgentEntry, error: string): void {
    if (!entry.pending) return; // already settled naturally
    const pending = entry.pending;
    const inFlight = entry.inFlightHostCalls.size;
    this.dropAgent(agentKey, entry);
    // Preserve any output the run streamed before it wedged — a long task that
    // printed progress then timed out shouldn't lose that context.
    this.settleRun(pending, {
      stdout: pending.stdoutAccum,
      stderr: pending.stderrAccum,
      error: `${error}${this.inFlightSuffix(inFlight)}`,
    });
  }

  private settleRun(pending: PendingRun, result: JsExecResult): void {
    clearTimeout(pending.watchdogTimer);
    if (pending.abortTerminateTimer) clearTimeout(pending.abortTerminateTimer);
    if (pending.onAbort) pending.signal.removeEventListener("abort", pending.onAbort);
    pending.resolve(result);
  }

  /** Hard-kill and forget this agent's worker; releases its semaphore permit. Isolated to this agentKey only. */
  private dropAgent(agentKey: string, entry: AgentEntry): void {
    if (this.agents.get(agentKey) !== entry) return; // already dropped/replaced
    this.agents.delete(agentKey);
    // Abnormal terminus funnel (crash / watchdog hard-kill / abort-terminate
    // fallback / idle teardown): the engine worker is being terminated outright,
    // so its own exec-teardown never runs — abort this entry's orphaned streams
    // here. (On idle teardown the set is already empty from the graceful
    // js_result path, so this is a no-op then.)
    this.abortEntryStreams(entry);
    this.clearIdleTimer(entry);
    entry.handle.onmessage = null;
    try {
      entry.handle.terminate();
    } catch {
      // Best-effort — the worker may already be gone.
    }
    this.semaphore.release();
  }

  private scheduleIdleTeardown(agentKey: string, entry: AgentEntry): void {
    this.clearIdleTimer(entry);
    entry.idleTimer = setTimeout(() => {
      this.dropAgent(agentKey, entry);
    }, this.idleTeardownMs);
  }

  private clearIdleTimer(entry: AgentEntry): void {
    if (entry.idleTimer) {
      clearTimeout(entry.idleTimer);
      entry.idleTimer = undefined;
    }
  }
}
