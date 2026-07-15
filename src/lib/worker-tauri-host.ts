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
//
// Wire format additions for JS engine worker spawning (javascript tool):
//   worker → main:
//     { __tauri: true, kind: "spawn_js_engine_worker", id }
//     { __tauri: true, kind: "terminate_js_engine_worker", workerId }  (fire-and-forget hard kill)
//   main → worker:
//     { __tauri: true, kind: "spawn_js_engine_worker_response", id, port }
//     { __tauri: true, kind: "spawn_js_engine_worker_response", id, error }
//     { __tauri: true, kind: "js_engine_worker_crashed", spawnId, error }
//   Unlike tool workers, the returned port also carries the js-engine wire
//   protocol directly (js_run/js_result/js_host_call/js_host_result/js_abort,
//   see src/agent/js-engine/types.ts) plus an untagged { type: "crashed" }
//   for a post-handoff crash — JsEngineManager reads that port, not this host.
//   `id` from the spawn call doubles as `workerId` for the terminate message.

import { invoke, transformCallback } from "@tauri-apps/api/core";
// Import the tool-worker bundle URL for main-thread spawning (Android workaround).
// On Android, nested workers (spawned from inside a worker) are rejected by
// WebView 148. The agent worker requests spawning via the __tauri proxy; we
// create the worker here on the main thread where it always succeeds.
import toolWorkerUrl from "../tool-worker/entry.ts?worker&url";
// Same nested-worker workaround for the JS engine worker (javascript tool).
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
      case "spawn_tool_worker": {
        // Android WebView 148 rejects nested workers (workers spawned from inside
        // a worker). The agent worker delegates spawning to us here on the main
        // thread. We spawn the tool worker, create a MessageChannel, wire one port
        // to the tool worker, and transfer the other port to the agent worker.
        const spawnId = msg.id as number;
        try {
          const { worker: toolWorker, channel } = createWorkerChannel(toolWorkerUrl);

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

          // port1 → agent worker (tool pool uses this to communicate)
          // port2 → tool worker (tool worker uses self.onmessage / self.postMessage)
          //
          // Wire port2 as the tool worker's communication channel via a relay
          // that intercepts spawn_child_worker requests from the tool worker.
          toolWorker.onmessage = makeToolWorkerRelayHandler(toolWorker, channel.port2);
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
      case "spawn_js_engine_worker": {
        // Same nested-worker workaround as spawn_tool_worker, for the JS
        // engine worker (javascript tool). Unlike tool workers, the engine
        // worker never spawns children — no relay interception needed, just
        // a direct pass-through between the worker and port2.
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
              // can reject the in-flight run and drop the worker for respawn —
              // same pattern as spawnChildWorkerAndRespond's late-crash path.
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
      case "spawn_child_worker": {
        // Spawns a fresh tool worker for a subprocess (e.g. coreutils.wasm).
        // Semantics are identical to spawn_tool_worker: the main thread creates
        // a new Worker instance and wires a MessageChannel to it, returning
        // port1 to the agent worker. The moduleName is informational (passed
        // for logging); the actual module bytes travel in the "run" message
        // the agent sends via the returned port.
        const childSpawnId = msg.id as number;
        const moduleName = msg.moduleName as string;
        spawnChildWorkerAndRespond(childSpawnId, moduleName, (response, transfer) => {
          worker.postMessage(response, transfer);
        });
        return;
      }
      default:
        console.warn("[worker-tauri-host] unknown proxy kind:", msg.kind);
    }
  }

  /**
   * Build a relay handler for a tool worker.
   *
   * Messages that look like spawn_child_worker requests (from spawn-proxy.ts in
   * the tool worker) are intercepted here on the main thread: a fresh child
   * Worker is created and a port is returned directly to the requesting tool
   * worker. All other messages are forwarded to port2 (→ agent worker).
   *
   * This is necessary because tool workers cannot reach worker-tauri-proxy.ts
   * (which only runs in the agent worker), so they use spawn-proxy.ts instead.
   * The main thread is the only place that can create new Workers on Android.
   */
  function makeToolWorkerRelayHandler(
    toolWorker: Worker,
    port2: MessagePort,
  ): (ev: MessageEvent) => void {
    return (ev: MessageEvent) => {
      const data = ev.data;
      if (!isProxyMessage(data)) {
        // Not a proxy message — forward to port2 (agent worker side).
        port2.postMessage(data);
        return;
      }
      switch (data.kind) {
        case "spawn_child_worker": {
          // Tool worker is requesting a child worker for a subprocess spawn.
          const id = data.id as number;
          const moduleName = data.moduleName as string;
          spawnChildWorkerAndRespond(id, moduleName, (response, transfer) => {
            toolWorker.postMessage(response, transfer);
          });
          return;
        }
        case "invoke": {
          // Tool worker is calling a Tauri command (e.g. fs_read_file for T7).
          // Relay via the main thread's real invoke, then post the response back.
          const id = data.id as number;
          invoke(data.cmd as string, data.args as Record<string, unknown> | undefined)
            .then((value) => {
              toolWorker.postMessage({ __tauri: true, kind: "invoke_response", id, ok: true, value });
            })
            .catch((err: unknown) => {
              toolWorker.postMessage({
                __tauri: true,
                kind: "invoke_response",
                id,
                ok: false,
                error: err instanceof Error ? err.message : String(err),
              });
            });
          return;
        }
        default:
          // Unknown proxy kind from tool worker — forward to port2.
          port2.postMessage(data);
      }
    };
  }

  return () => {
    worker.onmessage = originalOnMessage;
  };
}

/**
 * Create a fresh child Worker for a subprocess, wire it up, and call
 * `respond` with the spawn_child_worker_response message (and transfer list).
 *
 * Used by both:
 * - The agent worker path (spawn_child_worker from worker-tauri-proxy.ts)
 * - The tool worker path (spawn_child_worker from spawn-proxy.ts), intercepted
 *   in makeToolWorkerRelayHandler.
 *
 * `respond` is called with the postMessage payload and transfer list so the
 * caller can route the response to the correct target (agent worker or tool
 * worker).
 */
function spawnChildWorkerAndRespond(
  spawnId: number,
  moduleName: string,
  respond: (message: Record<string, unknown>, transfer: Transferable[]) => void,
): void {
  try {
    const { worker: childWorker, channel } = createWorkerChannel(toolWorkerUrl);

    // port1 → caller (spawn handler posts "run", receives "done"/"crashed")
    // port2 → child worker (bridged via the relay pattern)
    //
    // The child worker may itself need to spawn grandchildren — use the same
    // intercepting relay so nested spawns also work.
    childWorker.onmessage = makeChildWorkerRelayHandler(childWorker, channel.port2);
    channel.port2.onmessage = (ev: MessageEvent) => childWorker.postMessage(ev.data);
    channel.port2.start();

    // Track whether the port has been transferred to the caller.  Before
    // transfer, an onerror rejects the spawn Promise via the `respond` channel.
    // After transfer, it posts a protocol-level `{ type: "crashed" }` message
    // through port2 so that spawnViaPort's port.onmessage handler sees it and
    // rejects the pending run — preventing an indefinite JSPI suspension.
    // (The 60 s inner timeout remains as a last-resort backstop.)
    let transferred = false;

    childWorker.onerror = (ev) => {
      const errorMsg = ev.message || `child worker (${moduleName}) crashed`;
      if (!transferred) {
        // Crash during module evaluation — reject the spawn Promise directly.
        respond(
          {
            __tauri: true,
            kind: "child_worker_crashed",
            spawnId,
            error: errorMsg,
          },
          [],
        );
      } else {
        // Late crash: the port was already handed to the caller.  Route a
        // `{ type: "crashed" }` protocol message through port2 so it arrives
        // on port1 (held by spawnViaPort) and is handled by its onmessage.
        try {
          channel.port2.postMessage({ type: "crashed", error: errorMsg });
        } catch {
          // port2 may already be closed — nothing more we can do.
        }
      }
    };

    console.log(`[worker-tauri-host] spawning child worker for module: ${moduleName}`);

    transferred = true;
    respond(
      {
        __tauri: true,
        kind: "spawn_child_worker_response",
        id: spawnId,
        port: channel.port1,
      },
      [channel.port1],
    );
  } catch (err) {
    respond(
      {
        __tauri: true,
        kind: "spawn_child_worker_response",
        id: spawnId,
        error: err instanceof Error ? err.message : String(err),
      },
      [],
    );
  }
}

/**
 * Build a relay handler for a child Worker (created by spawnChildWorkerAndRespond).
 *
 * Intercepts spawn_child_worker requests from the child so grandchild spawns
 * (deeply nested subprocess chains) are also handled on the main thread.
 * All other messages are forwarded to port2 (the caller's MessagePort).
 */
function makeChildWorkerRelayHandler(
  childWorker: Worker,
  port2: MessagePort,
): (ev: MessageEvent) => void {
  return (ev: MessageEvent) => {
    const data = ev.data;
    if (
      typeof data !== "object" ||
      data === null ||
      (data as { __tauri?: unknown }).__tauri !== true
    ) {
      // Not a proxy message — forward to port2 (caller side).
      port2.postMessage(data);
      return;
    }
    const kind = (data as { kind?: unknown }).kind;
    if (kind === "spawn_child_worker") {
      const id = (data as Record<string, unknown>).id as number;
      const moduleName = (data as Record<string, unknown>).moduleName as string;
      spawnChildWorkerAndRespond(id, moduleName, (response, transfer) => {
        childWorker.postMessage(response, transfer);
      });
      return;
    }
    if (kind === "invoke") {
      // Child worker (subprocess) calling a Tauri command — relay via main thread.
      const d = data as Record<string, unknown>;
      const id = d["id"] as number;
      invoke(d["cmd"] as string, d["args"] as Record<string, unknown> | undefined)
        .then((value) => {
          childWorker.postMessage({ __tauri: true, kind: "invoke_response", id, ok: true, value });
        })
        .catch((err: unknown) => {
          childWorker.postMessage({
            __tauri: true,
            kind: "invoke_response",
            id,
            ok: false,
            error: err instanceof Error ? err.message : String(err),
          });
        });
      return;
    }
    // Default: forward to port2 (caller side).
    port2.postMessage(data);
  };
}
