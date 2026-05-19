// src/tool-worker/spawn-proxy.ts
//
// Minimal proxy for the tool worker: child-worker spawning + Tauri invoke relay.
//
// The tool worker runs in a Worker created by the main thread. It has no
// access to `@tauri-apps/api` or the full worker-tauri-proxy machinery.
//
// This module provides two relay functions:
//
// 1. `spawnChildWorkerFromToolWorker` — asks the main thread to spawn a child
//    Worker for subprocess execution. Posts:
//      { __tauri: true, kind: "spawn_child_worker", id, moduleName }
//    and awaits:
//      { __tauri: true, kind: "spawn_child_worker_response", id, port }
//
// 2. `toolWorkerInvoke` — calls a Tauri command from inside the tool worker.
//    Posts:
//      { __tauri: true, kind: "invoke", id, cmd, args }
//    and awaits:
//      { __tauri: true, kind: "invoke_response", id, ok, value | error }
//
// Both relay through the main thread which handles the actual Tauri IPC in
// worker-tauri-host.ts (`makeToolWorkerRelayHandler`).
//
// Wire format mirrors worker-tauri-proxy.ts to keep both relay paths uniform.

type PendingChildSpawn = {
  resolve: (port: MessagePort) => void;
  reject: (err: Error) => void;
};

type PendingInvoke = {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
};

let childSpawnIdCounter = 1;
const pendingChildSpawns = new Map<number, PendingChildSpawn>();

let invokeIdCounter = 1;
const pendingInvokes = new Map<number, PendingInvoke>();

function isSpawnProxyMessage(data: unknown): data is { __tauri: true; kind: string } & Record<string, unknown> {
  return typeof data === "object" && data !== null && (data as { __tauri?: unknown }).__tauri === true;
}

/** Install the spawn-response and invoke-response message listener. Called once at module load. */
function installListener(): void {
  self.addEventListener("message", (ev: MessageEvent) => {
    const data = ev.data;
    if (!isSpawnProxyMessage(data)) return;
    switch (data.kind) {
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
        const spawnId = data.spawnId as number;
        const pending = pendingChildSpawns.get(spawnId);
        if (pending) {
          pendingChildSpawns.delete(spawnId);
          pending.reject(new Error(String(data.error ?? "child worker failed to load")));
        }
        return;
      }
      case "invoke_response": {
        const id = data.id as number;
        const pending = pendingInvokes.get(id);
        if (!pending) return;
        pendingInvokes.delete(id);
        if (data.ok) {
          pending.resolve(data.value);
        } else {
          pending.reject(new Error(String(data.error ?? "invoke failed")));
        }
        return;
      }
    }
  });
}

// Only install the listener when running inside a Worker. Importing this
// module in Node/vitest for unit-testing skips this side-effectful call.
if (typeof self !== "undefined") {
  installListener();
}

/**
 * Ask the main thread to spawn a child worker for a subprocess and return a
 * MessagePort connected to it. The main thread intercepts this message in
 * worker-tauri-host.ts (the relay branch for tool workers).
 *
 * The moduleName is informational — used for logging. The actual
 * WebAssembly.Module bytes travel in the "run" message posted through the
 * returned port by the caller (spawnViaPort in wasi-ext-syscalls-impl.ts).
 */
export function spawnChildWorkerFromToolWorker(moduleName: string): Promise<MessagePort> {
  const id = childSpawnIdCounter++;
  return new Promise<MessagePort>((resolve, reject) => {
    pendingChildSpawns.set(id, { resolve, reject });
    (self as unknown as { postMessage(m: unknown): void }).postMessage({
      __tauri: true,
      kind: "spawn_child_worker",
      id,
      moduleName,
    });
  });
}

/**
 * Call a Tauri command from inside the tool worker.
 *
 * Posts `{ __tauri: true, kind: "invoke", id, cmd, args }` to the main thread
 * via `self.postMessage`. The main thread relay in `makeToolWorkerRelayHandler`
 * (worker-tauri-host.ts) handles it and returns an `invoke_response`.
 *
 * Signature matches `invoke` from `@tauri-apps/api/core` so callers can use
 * this as a drop-in replacement when running inside a tool worker.
 */
export function toolWorkerInvoke<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const id = invokeIdCounter++;
  return new Promise<T>((resolve, reject) => {
    pendingInvokes.set(id, {
      resolve: (v) => resolve(v as T),
      reject,
    });
    (self as unknown as { postMessage(m: unknown): void }).postMessage({
      __tauri: true,
      kind: "invoke",
      id,
      cmd,
      args: args ?? {},
    });
  });
}
