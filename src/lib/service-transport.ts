// Service transport for PiRpcClient — Phase 6 Task 5d.
//
// Provides `createServicePort()` which returns an `RpcClientPort` that
// communicates with the agent worker running in the AgentService hidden WebView
// via Tauri IPC commands:
//
//   UI → agent:  invoke("agent_send", { msg: JSON.stringify(cmd) })
//                → Rust pushes to AGENT_SEND_QUEUE
//                → AgentService poll loop calls pollAgentSendMessages() JNI
//                → evaluateJavascript("window.__agentBridgeRecv(msg)")
//                → agent-only-entry.ts forwards to agentWorker.postMessage(data)
//
//   Agent → UI:  agent-only-entry.ts calls invoke("agent_recv", { msg })
//                → Rust emits "agent_bridge_msg" Tauri event to main window
//                → listen("agent_bridge_msg") fires
//                → port.onmessage?.({ data: JSON.parse(msg) })
//
// The port is compatible with PiRpcClient's `attach(port)` API (same
// RpcClientPort interface used by the Worker MessagePort transport).
//
// ## Lifecycle
//
// Call `createServicePort()` once when attaching to the service. The returned
// port sets up the Tauri event listener. Call `port.dispose()` to remove the
// listener when done (e.g. when switching back to the in-process worker).
//
// ## Non-Android
//
// On desktop (non-Android), this module can be imported safely but the port
// should never be used — `get_agent_service_status` returns `running: false`
// so App.tsx won't create a service port.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { RpcClientPort } from "../pi-rpc/client";

/**
 * A PiRpcClient-compatible port that relays messages to/from the AgentService
 * worker via Tauri IPC commands (agent_send / agent_recv).
 *
 * Adds a `dispose()` method to clean up the Tauri event listener when the
 * transport is no longer needed.
 */
export interface ServiceRpcPort extends RpcClientPort {
  /** Remove the Tauri event listener. Call when switching away from service mode. */
  dispose(): void;
}

/**
 * Concrete implementation of ServiceRpcPort.
 * Class form is needed because the interface's `onmessage` is a mutable property
 * that PiRpcClient sets after construction via `attach(port)`.
 */
class ServiceRpcPortImpl implements ServiceRpcPort {
  onmessage: ((event: { data: unknown }) => void) | null = null;
  private unlisten: UnlistenFn | null = null;

  setUnlisten(fn: UnlistenFn): void {
    this.unlisten = fn;
  }

  postMessage(data: unknown): void {
    const msg = JSON.stringify(data);
    invoke("agent_send", { msg }).catch((err) => {
      console.error("[service-transport] agent_send failed:", err);
    });
  }

  dispose(): void {
    this.unlisten?.();
    this.unlisten = null;
  }
}

/**
 * Create a ServiceRpcPort and register the Tauri "agent_bridge_msg" event
 * listener that delivers messages from the service WebView to the UI.
 *
 * @returns A Promise that resolves to the port once the event listener is set up.
 */
export async function createServicePort(): Promise<ServiceRpcPort> {
  const port = new ServiceRpcPortImpl();

  // Listen for messages from the service WebView relayed by Rust.
  const unlisten = await listen<string>("agent_bridge_msg", (event) => {
    if (!port.onmessage) return;
    try {
      const data = JSON.parse(event.payload) as unknown;
      port.onmessage({ data });
    } catch (err) {
      console.error("[service-transport] agent_bridge_msg parse error:", err);
    }
  });

  port.setUnlisten(unlisten);
  return port;
}

/**
 * Result of `get_agent_service_status` Tauri command.
 */
export interface AgentServiceStatus {
  running: boolean;
  agent_ready: boolean;
  /** True when the service is running but SYSTEM_ALERT_WINDOW was not granted. */
  overlay_permission_denied: boolean;
}

/**
 * Query whether the AgentService is running and its worker has booted.
 * On non-Android this always returns `{ running: false, agent_ready: false }`.
 */
export async function getAgentServiceStatus(): Promise<AgentServiceStatus> {
  return invoke<AgentServiceStatus>("get_agent_service_status");
}

/**
 * Start the Android foreground AgentService.
 * On non-Android this is a no-op.
 */
export async function startAgentService(): Promise<void> {
  return invoke<void>("start_agent_service");
}

/**
 * Stop the Android foreground AgentService.
 * On non-Android this is a no-op.
 */
export async function stopAgentService(): Promise<void> {
  return invoke<void>("stop_agent_service");
}

/**
 * Minimal shape of `PiRpcClient` needed to gate a stop on the agent_settled
 * signal (see `src/pi-rpc/client.ts`'s `isSettled`/`onSettled`). Kept
 * structural rather than importing `PiRpcClient` itself, since this module
 * only needs this one narrow slice of it.
 */
export interface SettledSignal {
  readonly isSettled: boolean;
  onSettled(handler: () => void): () => void;
}

/**
 * Stop the Android foreground AgentService once the agent is fully settled
 * (`agent_settled` — idle, including any queued follow-ups drained) rather
 * than merely at `agent_end`. `agent_settled` is strictly later than
 * `agent_end` (see docs/architecture/foreground-service.md and
 * pi-rpc-server.ts's handleSessionEvent), so gating on it avoids tearing the
 * service down mid-turn or before a queued follow-up starts.
 *
 * As of Task 11 (Pi 0.80 migration), nothing in PiDroid calls
 * `stopAgentService()` automatically — it's only ever invoked explicitly
 * (there is no current "teardown on idle" trigger to redirect from
 * `agent_end`; verified via a full grep of `src/`, `src-tauri/`, and the
 * Kotlin `AgentService`/`MainActivity` sources — see the Task 11 report).
 * This helper is the safe primitive for whenever such a trigger is added:
 * it makes the eventual caller correct by construction, without inventing a
 * new automatic-stop policy/timing decision here (out of scope for this task).
 *
 * Does not alter `stopAgentService()`'s own no-op-on-non-Android behavior,
 * and does not touch the service's start path.
 */
export function stopAgentServiceWhenSettled(client: SettledSignal): Promise<void> {
  if (client.isSettled) {
    return stopAgentService();
  }
  return new Promise((resolve, reject) => {
    const unsubscribe = client.onSettled(() => {
      unsubscribe();
      stopAgentService().then(resolve, reject);
    });
  });
}

/**
 * Update the persistent foreground notification to show the current session name.
 *
 * On Android this refreshes the existing notification in-place (no sound/vibration)
 * so the user can see which session is active while the app is backgrounded.
 * On non-Android this is a no-op (desktop has no foreground service).
 *
 * @param title  Notification title, e.g. "PiDroid agent"
 * @param text   Notification body, e.g. the session name or "New session"
 */
export async function updateAgentNotification(title: string, text: string): Promise<void> {
  return invoke<void>("update_agent_notification", { title, text });
}

/**
 * Open the Android overlay permission settings page for PiDroid.
 * Calls the `open_overlay_settings` Tauri command, which fires
 * Settings.ACTION_MANAGE_OVERLAY_PERMISSION via a Kotlin Intent.
 * On non-Android this is a no-op.
 */
export async function openOverlaySettings(): Promise<void> {
  return invoke<void>("open_overlay_settings");
}
