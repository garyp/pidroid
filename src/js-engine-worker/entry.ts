// JS engine worker entry — a small, dedicated worker hosting one QuickJsEngine.
// Static import only: no WASI, no mount-table setup, no subprocess-spawn
// relay, no compiled-module transfer (SC10 — grep this directory for those
// tool-worker-only concepts and find nothing). One in-flight run at a time;
// the agent worker's
// JsEngineManager enforces this too, defensively, but the worker guards
// against overlap independently since asyncify permits only one suspended
// execution per WASM instance (spec §2.2).
//
// Wire protocol (src/agent/js-engine/types.ts): receives js_run/js_abort,
// streams incremental console output as js_stream, replies js_result on
// completion; fulfills JsHostApi by relaying js_host_call over the same port
// and awaiting js_host_result (the agent worker services these via
// createFsHostApi(invoke) — see src/agent/worker.ts).
import { QuickJsEngine } from "../agent/js-engine/quickjs-engine";
import {
  parseJsEngineWireMessage,
  type JsHostApi,
  type JsHostMethod,
  type JsResultMessage,
} from "../agent/js-engine/types";

export interface PortLike {
  postMessage(message: unknown): void;
  onmessage: ((ev: { data: unknown }) => void) | null;
  start?(): void;
}

interface PendingHostCall {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
}

/**
 * Owns per-port state (pending host calls, the in-flight run) so a fake port
 * in tests doesn't leak into a second test. Exported for unit tests; the
 * module-scope singleton below is what actually wires to `self`.
 */
export class JsEngineWorkerEntry {
  private readonly engine = new QuickJsEngine();
  private hostCallIdCounter = 1;
  private readonly pendingHostCalls = new Map<number, PendingHostCall>();
  private inFlight: { id: number; controller: AbortController } | undefined;

  constructor(private readonly port: PortLike) {}

  handleMessage(data: unknown): void {
    const msg = parseJsEngineWireMessage(data);
    if (!msg) return;
    switch (msg.kind) {
      case "js_run":
        this.handleRun(msg.id, msg.code, msg.timeout);
        return;
      case "js_abort":
        if (this.inFlight?.id === msg.id) this.inFlight.controller.abort();
        return;
      case "js_host_result": {
        const pending = this.pendingHostCalls.get(msg.id);
        if (!pending) return;
        this.pendingHostCalls.delete(msg.id);
        if (msg.error !== undefined) pending.reject(new Error(msg.error));
        else pending.resolve(msg.value);
        return;
      }
      // js_result / js_stream / js_host_call are outbound-only from this worker.
      case "js_result":
      case "js_stream":
      case "js_host_call":
        return;
    }
  }

  private handleRun(id: number, code: string, timeout: number): void {
    if (this.inFlight) {
      this.postResult({
        kind: "js_result",
        id,
        stdout: "",
        stderr: "",
        error: "engine worker busy with another run",
      });
      return;
    }
    const controller = new AbortController();
    this.inFlight = { id, controller };
    this.engine
      .exec(code, {
        host: this.createRelayHostApi(),
        timeout,
        signal: controller.signal,
        // Relay incremental console output to the agent worker for the live UI.
        // id-correlated so the manager can match it to the pending run.
        onOutput: (delta) => {
          this.port.postMessage({ kind: "js_stream", id, stdout: delta.stdout, stderr: delta.stderr });
        },
      })
      .then((result) => {
        this.postResult({
          kind: "js_result",
          id,
          stdout: result.stdout,
          stderr: result.stderr,
          returnValue: result.returnValue,
          error: result.error,
        });
      })
      .catch((err: unknown) => {
        this.postResult({
          kind: "js_result",
          id,
          stdout: "",
          stderr: "",
          error: err instanceof Error ? err.message : String(err),
        });
      })
      .finally(() => {
        if (this.inFlight?.id === id) this.inFlight = undefined;
      });
  }

  private postResult(msg: JsResultMessage): void {
    this.port.postMessage(msg);
  }

  private createRelayHostApi(): JsHostApi {
    const call = <T>(method: JsHostMethod, args: unknown[]): Promise<T> => {
      const id = this.hostCallIdCounter++;
      return new Promise<T>((resolve, reject) => {
        this.pendingHostCalls.set(id, { resolve: resolve as (value: unknown) => void, reject });
        this.port.postMessage({ kind: "js_host_call", id, method, args });
      });
    };
    return {
      readFile: (path) => call("readFile", [path]),
      writeFile: (path, data) => call("writeFile", [path, data]),
      readdir: (path) => call("readdir", [path]),
      stat: (path) => call("stat", [path]),
      exists: (path) => call("exists", [path]),
      mkdir: (path) => call("mkdir", [path]),
      glob: (pattern, cwd) => call("glob", [pattern, cwd]),
      // The guest fetch() uses fetchOpen/fetchRead/fetchAbort below now, but
      // this buffered relay is RETAINED for the `web_fetch` extension, which
      // calls netHostApi.fetch directly (worker.ts).
      fetch: (req, body) => call("fetch", [req, body]),
      fetchOpen: (req, body) => call("fetchOpen", [req, body]),
      fetchRead: (streamId, maxBytes) => call("fetchRead", [streamId, maxBytes]),
      fetchAbort: (streamId) => call("fetchAbort", [streamId]),
    };
  }
}

// Only wire up the real worker message handler when running inside a Worker.
// Importing this module in Node/vitest for unit-testing JsEngineWorkerEntry
// directly (with a fake port) skips this side-effectful assignment.
if (typeof self !== "undefined") {
  const port: PortLike = self as unknown as PortLike;
  const worker = new JsEngineWorkerEntry(port);
  self.onmessage = (ev: MessageEvent) => worker.handleMessage(ev.data);
}
