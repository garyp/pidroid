// Main-thread host for the worker-side Tauri IPC proxy.
//
// The worker's `__TAURI_INTERNALS__` (see src/agent/worker-tauri-proxy.ts)
// posts `{ __tauri: true, kind: ... }` messages to this side. This module
// dispatches them: invoke calls become real Tauri invokes, callbacks become
// real `transformCallback` registrations whose results are forwarded back
// to the worker.
//
// Attach with `attachWorkerTauriHost(worker)` after the Worker is constructed
// but before the worker's first task begins, so no proxy messages are lost.
//
// Wire format additions for child-worker spawning (spawn_child_worker):
//   worker → main:
//     { __tauri: true, kind: "spawn_child_worker", id, moduleName }
//   main → worker:
//     { __tauri: true, kind: "spawn_child_worker_response", id, port }
//     { __tauri: true, kind: "spawn_child_worker_response", id, error }
//     { __tauri: true, kind: "child_worker_crashed", spawnId, error }

import { invoke, transformCallback } from "@tauri-apps/api/core";
// Import the tool-worker bundle URL for main-thread spawning (Android workaround).
// On Android, nested workers (spawned from inside a worker) are rejected by
// WebView 148. The agent worker requests spawning via the __tauri proxy; we
// create the worker here on the main thread where it always succeeds.
import toolWorkerUrl from "../tool-worker/entry.ts?worker&url";

interface ProxyMessage {
  __tauri: true;
  kind: string;
  [key: string]: unknown;
}

function isProxyMessage(data: unknown): data is ProxyMessage {
  return typeof data === "object" && data !== null && (data as { __tauri?: unknown }).__tauri === true;
}

export function attachWorkerTauriHost(worker: Worker): () => void {
  // workerCallbackId → mainCallbackId. The Rust side ultimately receives
  // mainCallbackId; whenever the main thread invokes that callback, we
  // forward to the worker with workerCallbackId so it dispatches to the
  // original handler.
  const workerToMainCallbackId = new Map<number, number>();

  const originalOnMessage = worker.onmessage;

  worker.addEventListener("message", (event: MessageEvent) => {
    const data = event.data;
    if (!isProxyMessage(data)) return;
    handle(data).catch((err) => {
      console.error("[worker-tauri-host] dispatch failed:", err);
    });
  });

  function rewriteChannelMarkers(value: unknown): unknown {
    if (typeof value === "string") {
      const match = /^__CHANNEL__:(\d+)$/.exec(value);
      if (match) {
        const workerId = Number(match[1]);
        const mainId = workerToMainCallbackId.get(workerId);
        if (mainId === undefined) {
          console.warn(
            "[worker-tauri-host] channel marker references unregistered workerCallbackId",
            workerId,
          );
          return value;
        }
        return `__CHANNEL__:${mainId}`;
      }
      return value;
    }
    if (Array.isArray(value)) return value.map(rewriteChannelMarkers);
    if (value && typeof value === "object") {
      const out: Record<string, unknown> = {};
      for (const [k, v] of Object.entries(value)) out[k] = rewriteChannelMarkers(v);
      return out;
    }
    return value;
  }

  async function handle(msg: ProxyMessage): Promise<void> {
    switch (msg.kind) {
      case "register_callback": {
        const workerCallbackId = msg.workerCallbackId as number;
        const once = !!msg.once;
        const mainCallbackId = transformCallback((data: unknown) => {
          worker.postMessage({
            __tauri: true,
            kind: "callback",
            workerCallbackId,
            args: data,
          });
        }, once);
        workerToMainCallbackId.set(workerCallbackId, mainCallbackId);
        return;
      }
      case "unregister_callback": {
        const workerCallbackId = msg.workerCallbackId as number;
        workerToMainCallbackId.delete(workerCallbackId);
        return;
      }
      case "invoke": {
        const id = msg.id as number;
        try {
          const rewrittenArgs = rewriteChannelMarkers(msg.args);
          const value = await invoke(
            msg.cmd as string,
            rewrittenArgs as Record<string, unknown> | undefined,
            (msg.options as never) ?? undefined,
          );
          worker.postMessage({
            __tauri: true,
            kind: "invoke_response",
            id,
            ok: true,
            value,
          });
        } catch (err) {
          worker.postMessage({
            __tauri: true,
            kind: "invoke_response",
            id,
            ok: false,
            error: err instanceof Error ? err.message : String(err),
          });
        }
        return;
      }
      case "spawn_tool_worker": {
        // Android WebView 148 rejects nested workers (workers spawned from inside
        // a worker). The agent worker delegates spawning to us here on the main
        // thread. We spawn the tool worker, create a MessageChannel, wire one port
        // to the tool worker, and transfer the other port to the agent worker.
        const spawnId = msg.id as number;
        try {
          const toolWorker = new Worker(
            new URL(toolWorkerUrl, import.meta.url),
            { type: "module" },
          );

          // Forward evaluation-time errors (e.g. import failure, syntax error in
          // entry.ts) as a `tool_worker_crashed` proxy event so ToolPool can
          // fail-fast instead of waiting the full 5-minute timeout. This fires
          // even if the error occurs before entry.ts's own try/catch can run —
          // which is precisely the gap the tool-worker's `{ type: "crashed" }`
          // protocol message cannot cover.
          toolWorker.onerror = (ev) => {
            worker.postMessage({
              __tauri: true,
              kind: "tool_worker_crashed",
              spawnId,
              error: ev.message || "tool worker failed to load",
            });
          };

          const channel = new MessageChannel();
          // port1 → agent worker (tool pool uses this to communicate)
          // port2 → tool worker (tool worker uses self.onmessage / self.postMessage)
          //
          // Wire port2 as the tool worker's communication channel:
          // Relay messages between the tool worker and port2 (plain clone — no
          // transfer; correctness first, performance can be optimised later).
          toolWorker.onmessage = (ev: MessageEvent) => channel.port2.postMessage(ev.data);
          channel.port2.onmessage = (ev: MessageEvent) => toolWorker.postMessage(ev.data);
          channel.port2.start();

          // Transfer port1 to the agent worker so ToolPool can use it.
          worker.postMessage(
            {
              __tauri: true,
              kind: "spawn_tool_worker_response",
              id: spawnId,
              port: channel.port1,
            },
            [channel.port1],
          );
        } catch (err) {
          worker.postMessage({
            __tauri: true,
            kind: "spawn_tool_worker_response",
            id: spawnId,
            error: err instanceof Error ? err.message : String(err),
          });
        }
        return;
      }
      case "spawn_child_worker": {
        // Spawns a fresh tool worker for a subprocess (e.g. coreutils.wasm).
        // Semantics are identical to spawn_tool_worker: the main thread creates
        // a new Worker instance and wires a MessageChannel to it, returning
        // port1 to the agent worker. The moduleName is informational (passed
        // for logging); the actual module bytes travel in the "run" message
        // the agent sends via the returned port.
        const childSpawnId = msg.id as number;
        const moduleName = msg.moduleName as string;
        try {
          const childWorker = new Worker(
            new URL(toolWorkerUrl, import.meta.url),
            { type: "module" },
          );

          // Forward evaluation-time errors as a `child_worker_crashed` event so
          // the agent worker's spawnChildWorker() Promise rejects immediately
          // rather than hanging until a timeout.
          childWorker.onerror = (ev) => {
            worker.postMessage({
              __tauri: true,
              kind: "child_worker_crashed",
              spawnId: childSpawnId,
              error: ev.message || `child worker (${moduleName}) failed to load`,
            });
          };

          const channel = new MessageChannel();
          // port1 → agent worker (spawn handler uses this to send "run" + receive "done")
          // port2 → child worker (relayed via the same bridge pattern as the primary)
          childWorker.onmessage = (ev: MessageEvent) => channel.port2.postMessage(ev.data);
          channel.port2.onmessage = (ev: MessageEvent) => childWorker.postMessage(ev.data);
          channel.port2.start();

          console.log(`[worker-tauri-host] spawning child worker for module: ${moduleName}`);

          worker.postMessage(
            {
              __tauri: true,
              kind: "spawn_child_worker_response",
              id: childSpawnId,
              port: channel.port1,
            },
            [channel.port1],
          );
        } catch (err) {
          worker.postMessage({
            __tauri: true,
            kind: "spawn_child_worker_response",
            id: childSpawnId,
            error: err instanceof Error ? err.message : String(err),
          });
        }
        return;
      }
      default:
        console.warn("[worker-tauri-host] unknown proxy kind:", msg.kind);
    }
  }

  return () => {
    worker.onmessage = originalOnMessage;
  };
}
