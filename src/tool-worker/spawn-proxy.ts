// src/tool-worker/spawn-proxy.ts
//
// Minimal spawn-child-worker proxy for the tool worker.
//
// The tool worker runs in a Worker created by the main thread. It has no
// access to `@tauri-apps/api` or the full worker-tauri-proxy machinery. When
// wash needs to spawn a child subprocess (wasi_ext_spawn), the spawn handler
// in wasi-ext-syscalls-impl.ts calls a registered `spawnChildWorker` function.
//
// This module provides that function. It posts a
//   { __tauri: true, kind: "spawn_child_worker", id, moduleName }
// message via `self.postMessage` and waits for a
//   { __tauri: true, kind: "spawn_child_worker_response", id, port }
// reply. The main thread relay in worker-tauri-host.ts intercepts these
// messages and creates a fresh Worker + MessageChannel, returning one port
// here and wiring the other to the new child worker.
//
// Wire format mirrors worker-tauri-proxy.ts to keep both relay paths uniform.

type PendingChildSpawn = {
  resolve: (port: MessagePort) => void;
  reject: (err: Error) => void;
};

let childSpawnIdCounter = 1;
const pendingChildSpawns = new Map<number, PendingChildSpawn>();

function isSpawnProxyMessage(data: unknown): data is { __tauri: true; kind: string } & Record<string, unknown> {
  return typeof data === "object" && data !== null && (data as { __tauri?: unknown }).__tauri === true;
}

/** Install the spawn-response message listener. Called once at module load. */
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
