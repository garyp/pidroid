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
// Wire format additions for JS engine worker spawning (javascript tool):
//   worker → main:
//     { __tauri: true, kind: "spawn_js_engine_worker", id }
//     { __tauri: true, kind: "terminate_js_engine_worker", workerId }  (fire-and-forget hard kill)
//   main → worker:
//     { __tauri: true, kind: "spawn_js_engine_worker_response", id, port }
//     { __tauri: true, kind: "spawn_js_engine_worker_response", id, error }
//     { __tauri: true, kind: "js_engine_worker_crashed", spawnId, error }
//   The returned port carries the js-engine wire protocol directly
//   (js_run/js_result/js_host_call/js_host_result/js_abort, see
//   src/agent/js-engine/types.ts) plus an untagged { type: "crashed" } for a
//   post-handoff crash — JsEngineManager reads that port, not this host.
//   `id` from the spawn call doubles as `workerId` for the terminate message.

import { invoke, transformCallback } from "@tauri-apps/api/core";
// Import the JS engine worker bundle URL for main-thread spawning. On Android,
// nested workers (spawned from inside a worker) are rejected by WebView 148.
// The agent worker requests spawning via the __tauri proxy; we create the
// worker here on the main thread where it always succeeds.
import jsEngineWorkerUrl from "../js-engine-worker/entry.ts?worker&url";

interface ProxyMessage {
  __tauri: true;
  kind: string;
  [key: string]: unknown;
}

function isProxyMessage(data: unknown): data is ProxyMessage {
  return typeof data === "object" && data !== null && (data as { __tauri?: unknown }).__tauri === true;
}

/**
 * Create a fresh Worker from a module URL alongside the MessageChannel used
 * to bridge it to its caller — the two steps every worker-spawn path below
 * needs before wiring up its own onerror/onmessage/tracking logic (which
 * differs enough per path — relay interception, crash tracking, termination
 * — that unifying past this point isn't a clear win). Returned together so
 * callers can't accidentally reference `channel` from a handler assigned
 * before it exists (spawn_js_engine_worker used to build the channel after
 * assigning `onerror`, relying on the handler only running asynchronously).
 */
function createWorkerChannel(url: string): { worker: Worker; channel: MessageChannel } {
  const worker = new Worker(new URL(url, import.meta.url), { type: "module" });
  return { worker, channel: new MessageChannel() };
}

export function attachWorkerTauriHost(worker: Worker): () => void {
  // workerCallbackId → mainCallbackId. The Rust side ultimately receives
  // mainCallbackId; whenever the main thread invokes that callback, we
  // forward to the worker with workerCallbackId so it dispatches to the
  // original handler.
  const workerToMainCallbackId = new Map<number, number>();

  // spawnId → the real JS engine Worker instance, so a later
  // terminate_js_engine_worker message can reach it. Entries are removed on
  // termination or on either crash path (see spawn_js_engine_worker below) —
  // never left to leak.
  const jsEngineWorkers = new Map<number, Worker>();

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
      case "spawn_js_engine_worker": {
        // Android WebView 148 rejects nested workers (workers spawned from
        // inside a worker). The agent worker delegates spawning to us here on
        // the main thread. The engine worker never spawns children — a direct
        // pass-through between the worker and port2 is all that's needed.
        const spawnId = msg.id as number;
        try {
          const { worker: jsEngineWorker, channel } = createWorkerChannel(jsEngineWorkerUrl);

          let transferred = false;
          jsEngineWorker.onerror = (ev) => {
            const errorMsg = ev.message || "js engine worker failed to load";
            jsEngineWorkers.delete(spawnId);
            if (!transferred) {
              worker.postMessage({
                __tauri: true,
                kind: "js_engine_worker_crashed",
                spawnId,
                error: errorMsg,
              });
            } else {
              // Late crash (after the port was handed to JsEngineManager):
              // forward a { type: "crashed" } protocol message through port2
              // so it arrives on port1, where JsEngineManager's port.onmessage
              // can reject the in-flight run and drop the worker for respawn.
              try {
                channel.port2.postMessage({ type: "crashed", error: errorMsg });
              } catch {
                // port2 may already be closed — nothing more to do.
              }
            }
          };

          channel.port2.onmessage = (ev: MessageEvent) => jsEngineWorker.postMessage(ev.data);
          jsEngineWorker.onmessage = (ev: MessageEvent) => channel.port2.postMessage(ev.data);
          channel.port2.start();

          // Tracked by spawnId so a later terminate_js_engine_worker message
          // (JsEngineManager's watchdog/abort-fallback hard kill) can reach
          // this exact instance.
          jsEngineWorkers.set(spawnId, jsEngineWorker);

          transferred = true;
          worker.postMessage(
            {
              __tauri: true,
              kind: "spawn_js_engine_worker_response",
              id: spawnId,
              port: channel.port1,
            },
            [channel.port1],
          );
        } catch (err) {
          worker.postMessage({
            __tauri: true,
            kind: "spawn_js_engine_worker_response",
            id: spawnId,
            error: err instanceof Error ? err.message : String(err),
          });
        }
        return;
      }
      case "terminate_js_engine_worker": {
        // Hard kill for JsEngineManager's watchdog / abort-terminate-fallback
        // (spec §2.4) — a real Worker.terminate(), not just closing our end of
        // the port. Fire-and-forget: no response expected or sent.
        const workerId = msg.workerId as number;
        const w = jsEngineWorkers.get(workerId);
        if (w) {
          w.terminate();
          jsEngineWorkers.delete(workerId);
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
