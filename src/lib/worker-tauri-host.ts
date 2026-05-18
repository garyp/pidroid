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

import { invoke, transformCallback } from "@tauri-apps/api/core";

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
      default:
        console.warn("[worker-tauri-host] unknown proxy kind:", msg.kind);
    }
  }

  return () => {
    worker.onmessage = originalOnMessage;
  };
}
