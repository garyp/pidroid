// Tauri IPC proxy for Web Workers.
//
// Tauri on Android does NOT inject `__TAURI_INTERNALS__` into Web Workers
// (Wry's init scripts only rewrite the main HTML document). To make
// `@tauri-apps/api/core`'s `invoke()` / `Channel` work from the worker,
// we install our own `__TAURI_INTERNALS__` here. It proxies every operation
// to the main thread via the worker's postMessage port, where a host
// (see src/lib/worker-tauri-host.ts) calls the real Tauri APIs and posts
// results back.
//
// Wire format on the worker port (all messages have `__tauri: true`):
//   worker → main:
//     { __tauri: true, kind: "invoke", id, cmd, args, options }
//     { __tauri: true, kind: "register_callback", workerCallbackId, once }
//     { __tauri: true, kind: "unregister_callback", workerCallbackId }
//     { __tauri: true, kind: "convert_file_src", path, protocol }   (sync-ish, returns via response)
//     { __tauri: true, kind: "spawn_tool_worker", id }   (Android nested-worker workaround)
//     { __tauri: true, kind: "spawn_child_worker", id, moduleName }  (child subprocess worker)
//     { __tauri: true, kind: "spawn_js_engine_worker", id }  (javascript tool's engine worker)
//   main → worker:
//     { __tauri: true, kind: "invoke_response", id, ok, value, error }
//     { __tauri: true, kind: "callback", workerCallbackId, args }
//     { __tauri: true, kind: "spawn_tool_worker_response", id, port } (transfers MessagePort)
//     { __tauri: true, kind: "tool_worker_crashed", spawnId, error }  (startup failure fast-path)
//     { __tauri: true, kind: "spawn_child_worker_response", id, port } (transfers MessagePort)
//     { __tauri: true, kind: "child_worker_crashed", spawnId, error }  (child startup failure)
//     { __tauri: true, kind: "spawn_js_engine_worker_response", id, port } (transfers MessagePort)
//     { __tauri: true, kind: "js_engine_worker_crashed", spawnId, error }  (startup failure fast-path)
//
// Channel objects serialize as `__CHANNEL__:${id}` where id comes from
// `transformCallback`. We hand out worker-local ids and let the host map
// them to real callback ids; when an invoke is sent we rewrite any
// `__CHANNEL__:` markers in args from worker ids to host ids.

import "../stubs/process-shim";

type Pending = {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
};

let workerCallbackIdCounter = 1;
const workerCallbacks = new Map<number, (data: unknown) => void>();

let invokeIdCounter = 1;
const pendingInvokes = new Map<number, Pending>();

type PendingSpawn = {
  resolve: (port: MessagePort) => void;
  reject: (err: Error) => void;
};
let spawnIdCounter = 1;
const pendingSpawns = new Map<number, PendingSpawn>();

// Separate pending map for child-worker spawn requests so they don't
// collide with the primary tool-worker spawn id space.
let childSpawnIdCounter = 1;
const pendingChildSpawns = new Map<number, PendingSpawn>();

// Separate pending map for JS engine worker spawn requests (js-tool.ts /
// JsEngineManager) — its own id space, same shape as tool-worker spawning.
let jsEngineSpawnIdCounter = 1;
const pendingJsEngineSpawns = new Map<number, PendingSpawn>();

// Tag for messages the proxy emits and consumes. Pi RPC messages have no
// `__tauri` field, so this is a clean discriminator.
function isProxyMessage(data: unknown): data is { __tauri: true; kind: string } & Record<string, unknown> {
  return typeof data === "object" && data !== null && (data as { __tauri?: unknown }).__tauri === true;
}

const port = self as unknown as {
  postMessage: (data: unknown) => void;
  addEventListener: (type: "message", listener: (e: MessageEvent) => void) => void;
};

port.addEventListener("message", (e: MessageEvent) => {
  const data = e.data;
  if (!isProxyMessage(data)) return;
  switch (data.kind) {
    case "invoke_response": {
      const id = data.id as number;
      const pending = pendingInvokes.get(id);
      if (!pending) return;
      pendingInvokes.delete(id);
      if (data.ok) {
        pending.resolve(data.value);
      } else {
        pending.reject(new Error(String(data.error ?? "tauri invoke error")));
      }
      return;
    }
    case "callback": {
      const id = data.workerCallbackId as number;
      const handler = workerCallbacks.get(id);
      if (!handler) return;
      handler(data.args);
      return;
    }
    case "spawn_tool_worker_response": {
      const id = data.id as number;
      const pending = pendingSpawns.get(id);
      if (!pending) return;
      pendingSpawns.delete(id);
      if (data.error) {
        pending.reject(new Error(String(data.error)));
      } else {
        pending.resolve(data.port as MessagePort);
      }
      return;
    }
    case "tool_worker_crashed": {
      // The main thread's worker.onerror fired during module evaluation —
      // before entry.ts could send its own { type: "crashed" } protocol message.
      // Reject the pending spawn so ToolPool.run() throws WorkerCrashedError
      // immediately instead of waiting the full 5-minute timeout.
      //
      // Post-spawn (late) crashes — where the child crashes AFTER entry.ts has
      // already evaluated and the run is in progress — are handled by the host
      // keeping childWorker.onerror active after transferring port1.  When it
      // fires post-transfer, the host posts a protocol-level { type: "crashed" }
      // message through port2, which arrives on port1 and is handled by
      // spawnViaPort's port.onmessage (rejects the pending run Promise).
      // See worker-tauri-host.ts spawnChildWorkerAndRespond.
      // The 60 s inner timeout in spawnViaPort remains as a last-resort backstop.
      const spawnId = data.spawnId as number;
      const pending = pendingSpawns.get(spawnId);
      if (pending) {
        pendingSpawns.delete(spawnId);
        pending.reject(new Error(String(data.error ?? "tool worker failed to load")));
      }
      return;
    }
    case "spawn_child_worker_response": {
      const id = data.id as number;
      const pending = pendingChildSpawns.get(id);
      if (!pending) return;
      pendingChildSpawns.delete(id);
      if (data.error) {
        pending.reject(new Error(String(data.error)));
      } else {
        pending.resolve(data.port as MessagePort);
      }
      return;
    }
    case "child_worker_crashed": {
      // The main thread's worker.onerror fired for the child worker during
      // module evaluation. Reject the pending spawnChildWorker() call so the
      // T5 spawn handler fails fast instead of hanging.
      const spawnId = data.spawnId as number;
      const pending = pendingChildSpawns.get(spawnId);
      if (pending) {
        pendingChildSpawns.delete(spawnId);
        pending.reject(new Error(String(data.error ?? "child worker failed to load")));
      }
      return;
    }
    case "spawn_js_engine_worker_response": {
      const id = data.id as number;
      const pending = pendingJsEngineSpawns.get(id);
      if (!pending) return;
      pendingJsEngineSpawns.delete(id);
      if (data.error) {
        pending.reject(new Error(String(data.error)));
      } else {
        pending.resolve(data.port as MessagePort);
      }
      return;
    }
    case "js_engine_worker_crashed": {
      // Mirrors tool_worker_crashed: the main thread's worker.onerror fired
      // during module evaluation, before entry.ts could wire up its own
      // message handler. Reject the pending spawn immediately so
      // JsEngineManager fails fast instead of waiting out the watchdog.
      const spawnId = data.spawnId as number;
      const pending = pendingJsEngineSpawns.get(spawnId);
      if (pending) {
        pendingJsEngineSpawns.delete(spawnId);
        pending.reject(new Error(String(data.error ?? "js engine worker failed to load")));
      }
      return;
    }
  }
});

function postProxy(message: Record<string, unknown>): void {
  port.postMessage({ __tauri: true, ...message });
}

function transformCallback(callback?: (data: unknown) => void, once = false): number {
  const id = workerCallbackIdCounter++;
  const handler = once
    ? (data: unknown) => {
        workerCallbacks.delete(id);
        callback?.(data);
      }
    : callback ?? (() => undefined);
  workerCallbacks.set(id, handler);
  postProxy({ kind: "register_callback", workerCallbackId: id, once });
  return id;
}

// Walk args and rewrite Channel markers if any. The Channel's
// SERIALIZE_TO_IPC_FN returns `__CHANNEL__:${id}` strings; JSON.stringify
// already converts. We perform the rewrite by JSON round-trip with a
// replacer — Tauri's own serialization does the same internally.
function serializeArgs(args: unknown): unknown {
  if (args == null) return args;
  // toJSON-aware deep copy. The worker callback id is the same id the host
  // also recognises (we registered it via register_callback), so no rewriting
  // is needed — both sides agree on the id space.
  return JSON.parse(JSON.stringify(args));
}

async function invoke<T>(cmd: string, args?: unknown, options?: unknown): Promise<T> {
  const id = invokeIdCounter++;
  return new Promise<T>((resolve, reject) => {
    pendingInvokes.set(id, {
      resolve: (v: unknown) => resolve(v as T),
      reject,
    });
    postProxy({
      kind: "invoke",
      id,
      cmd,
      args: serializeArgs(args),
      options: options ?? null,
    });
  });
}

function convertFileSrc(filePath: string, protocol = "asset"): string {
  // Best-effort: matches Tauri's default protocol mapping. If the app
  // overrides this, the host should send back via a synchronous invoke
  // round-trip — fine for now since we don't load image sources in the
  // worker.
  const path = encodeURIComponent(filePath);
  return `${protocol}://localhost/${path}`;
}

function runCallback(id: number, data: unknown): void {
  const handler = workerCallbacks.get(id);
  handler?.(data);
}

function unregisterCallback(id: number): void {
  workerCallbacks.delete(id);
  postProxy({ kind: "unregister_callback", workerCallbackId: id });
}

const internals = {
  invoke,
  transformCallback,
  unregisterCallback,
  runCallback,
  convertFileSrc,
  callbacks: workerCallbacks, // for any code that peeks; not load-bearing
  plugins: {
    path: {
      sep: "/",
      delimiter: ":",
    },
  },
};

(globalThis as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = internals;

/**
 * Ask the main thread to spawn a tool worker and return a MessagePort connected
 * to it. Used on Android where nested workers (workers spawned from inside a
 * worker) are rejected by WebView 148 regardless of URL type.
 *
 * The main thread spawns a page-level Worker, creates a MessageChannel,
 * wires one port to the tool worker, and transfers the other to us here.
 * We communicate with the tool worker exclusively through that MessagePort.
 */
export function spawnToolWorker(): Promise<MessagePort> {
  const id = spawnIdCounter++;
  return new Promise<MessagePort>((resolve, reject) => {
    pendingSpawns.set(id, { resolve, reject });
    postProxy({ kind: "spawn_tool_worker", id });
  });
}

/**
 * Ask the main thread to spawn a child tool worker for a subprocess (e.g.
 * coreutils.wasm) and return a MessagePort connected to it.
 *
 * The moduleName is informational — used by the host for logging. The actual
 * WebAssembly.Module bytes are sent via the "run" message the caller (T5's
 * spawn handler) posts through the returned port.
 *
 * Used on Android where nested workers are rejected by WebView 148. On the
 * desktop the same path is used for consistency.
 *
 * Rejects immediately if the child worker fails to evaluate (import error,
 * syntax error, etc.) via the `child_worker_crashed` proxy message.
 */
export function spawnChildWorker(moduleName: string): Promise<MessagePort> {
  const id = childSpawnIdCounter++;
  return new Promise<MessagePort>((resolve, reject) => {
    pendingChildSpawns.set(id, { resolve, reject });
    postProxy({ kind: "spawn_child_worker", id, moduleName });
  });
}

/**
 * Ask the main thread to spawn a JS engine worker (src/js-engine-worker/entry.ts)
 * and return a MessagePort connected to it, plus a workerId for later
 * termination. Same nested-worker workaround as spawnToolWorker — used by
 * JsEngineManager, one call per lazily-spawned per-agent engine worker (not
 * per tool run).
 *
 * A crash during module evaluation rejects this promise via
 * js_engine_worker_crashed. A crash *after* the port is handed off (mid-run,
 * or idle) is delivered as a `{ type: "crashed" }` message directly on the
 * returned port — JsEngineManager's port.onmessage handles that case, not
 * this file (this proxy's onmessage only sees `__tauri`-tagged messages).
 */
export function spawnJsEngineWorker(): Promise<{ port: MessagePort; workerId: number }> {
  const id = jsEngineSpawnIdCounter++;
  return new Promise<{ port: MessagePort; workerId: number }>((resolve, reject) => {
    pendingJsEngineSpawns.set(id, { resolve: (port) => resolve({ port, workerId: id }), reject });
    postProxy({ kind: "spawn_js_engine_worker", id });
  });
}

/**
 * Hard-kill a previously-spawned JS engine worker by the workerId returned
 * from spawnJsEngineWorker(). Fire-and-forget — no response is expected.
 * Used by JsEngineManager's watchdog and abort-terminate-fallback (spec §2.4);
 * closing the port alone (as ToolPool does for tool workers) is not a real
 * kill, and a wedged asyncify instance needs a guaranteed one.
 */
export function terminateJsEngineWorker(workerId: number): void {
  postProxy({ kind: "terminate_js_engine_worker", workerId });
}

export {};
