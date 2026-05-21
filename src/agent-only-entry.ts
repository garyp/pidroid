// Agent-only entry point — loaded by AgentService's hidden WebView (Phase 6 Task 5b/5c/5d).
//
// This page has no React UI. Its sole purpose is to boot the agent worker so
// the Pi coding agent runs inside the Android foreground service and survives
// the user backgrounding the app.
//
// ## Import order
//
// Order matters — same preamble requirements as src/agent/worker.ts:
//   1. process-shim installs globalThis.process and window alias before any
//      import that reads process.* or window.*.
//   2. service-tauri-internals installs __TAURI_INTERNALS__ before anything
//      that calls @tauri-apps/api/core's invoke(). This is specific to the
//      service WebView; the normal app uses Wry's injected script instead.
//
// ## Architecture (Phase 6 Task 5c)
//
// The service WebView is a raw Android WebView — Wry does not inject
// __TAURI_INTERNALS__ into it. We install our own __TAURI_INTERNALS__ below
// that routes invoke() calls through window.__tauriBridge (a JavascriptInterface
// registered by AgentService.TauriIpcBridge in Kotlin).
//
// The agent worker uses worker-tauri-proxy.ts to forward its IPC calls to this
// page via postMessage, and attachWorkerTauriHost() relays them to the real
// Tauri commands via our __TAURI_INTERNALS__ — exactly the same pattern that
// App.tsx uses for the main app WebView.
//
// ## 5c-direct IPC bridge flow (Tauri commands for the agent worker)
//
// This is the direct-dispatch path (shipped in 5c-direct, commit a84dcef).
// The earlier proxy path that routed through the main Activity WebView's JS
// context has been removed — it required the main Activity to be alive and
// died under memory pressure.
//
//   agent worker
//     → postMessage (worker-tauri-proxy)
//       → this page (message listener / attachWorkerTauriHost)
//         → window.__TAURI_INTERNALS__.invoke()  [our stub, service-tauri-internals.ts]
//           → window.__tauriBridge.invoke(callId, cmd, argsJson)  [Kotlin JavascriptInterface]
//             → serviceInvoke(callId, cmd, argsJson)  [JNI → service_ipc.rs]
//               → Tauri invoke_handler dispatch  [plugin:stronghold|*, fs_*, read_resource, …]
//                 → AgentService.onDirectIpcResult(callId, ok, json)  [static JVM callback]
//                   → MainWebViewHolder.onServiceIpcResult()  [routes to service WebView]
//                     → window.__tauriServiceCallback(callId, ok, json)  [evaluateJavascript]
//                       → our __TAURI_INTERNALS__.invoke() Promise resolves / rejects
//                         → worker-tauri-host relays result back to worker
//                           → worker-tauri-proxy resolves the pending invoke
//
// Requires only SERVICE_APP_HANDLE + JVM_STORE (both process-lifetime) —
// survives main Activity destruction under memory pressure.
//
// ## 5d Pi RPC relay flow (UI ↔ agent worker over Tauri IPC)
//
// UI → agent (outgoing from UI):
//   UI calls `invoke("agent_send", { msg })` → Rust stores in AGENT_SEND_QUEUE
//   AgentService poll loop (100 ms) calls `pollAgentSendMessages()` JNI export
//   → evaluateJavascript("window.__agentBridgeRecv(msg)")
//   → this page forwards msg to the worker via the port (see bridgePort below)
//
// Agent → UI (incoming from agent):
//   worker posts Pi RPC message → this page receives via bridgePort.onmessage
//   → this page calls `invoke("agent_recv", { msg })`
//   → Rust emits "agent_bridge_msg" Tauri event to the main window
//   → UI's listen("agent_bridge_msg") handler delivers msg to PiRpcClient

import "./stubs/process-shim";
import "./agent/service-tauri-internals";

import { invoke } from "@tauri-apps/api/core";
import { attachWorkerTauriHost } from "./lib/worker-tauri-host";

// Boot the agent worker. The worker uses its own `self` as the RPC port, which
// means messages flow between the worker and THIS page. attachWorkerTauriHost()
// intercepts the worker's __tauri proxy messages and forwards them to our
// __TAURI_INTERNALS__ stub, which routes them through TauriIpcBridge to Rust.
const agentWorker = new Worker(
  new URL("./agent/worker.ts", import.meta.url),
  { type: "module" },
);

// Attach the worker-tauri-host BEFORE the worker starts sending messages.
// This mirrors what App.tsx does for the main app WebView.
attachWorkerTauriHost(agentWorker);

agentWorker.addEventListener("error", (ev) => {
  console.error(
    "[pidroid:agent-only] agent worker error:",
    ev.message,
    ev,
  );
});

// ─────────────────────────────────────────────────────────────────────────────
// Phase 6 Task 5d — Pi RPC relay port
//
// bridgePort acts as the PiRpcServer's transport. When the worker sends a Pi
// RPC message (responses, events), bridgePort.onmessage is called and we relay
// the message to the UI via agent_recv. When the UI sends a command via
// agent_send, we call __agentBridgeRecv which invokes bridgePort.onmessage
// on the server's side — but here we need the reverse: we need to deliver the
// UI's message to the worker.
//
// The worker uses its `self` (the DedicatedWorkerGlobalScope) as the RPC port.
// Messages sent to the worker via agentWorker.postMessage() arrive in the worker
// at self.onmessage (= pi-rpc-server's port.onmessage). So our relay is:
//   UI → agent_send → poll → __agentBridgeRecv → agentWorker.postMessage
//   agentWorker → bridgePort.onmessage → agent_recv → UI event
// ─────────────────────────────────────────────────────────────────────────────

// Listen for Pi RPC messages from the worker and relay them to the UI.
agentWorker.addEventListener("message", (ev) => {
  const data = ev.data as { type?: string; __tauri?: boolean; __debug?: boolean };
  if (data && typeof data === "object") {
    // Skip Tauri proxy messages — already handled by attachWorkerTauriHost.
    if ((data as { __tauri?: unknown }).__tauri === true) return;
    if ((data as { __debug?: unknown }).__debug === true) return;

    // Log worker_ready for diagnostics (also caught by Rust's agent_recv handler
    // to set AGENT_WORKER_READY).
    if (data.type) {
      console.log("[pidroid:agent-only] worker message type:", data.type);
    }

    // Relay Pi RPC message to UI via agent_recv Tauri command.
    // agent_recv emits a "agent_bridge_msg" Tauri event on the main window.
    const msgJson = JSON.stringify(data);
    invoke("agent_recv", { msg: msgJson }).catch((err) => {
      console.error("[pidroid:agent-only] agent_recv invoke failed:", err);
    });
  }
});

// Install window.__agentBridgeRecv so AgentService's poll loop can deliver
// UI → agent messages by calling evaluateJavascript("window.__agentBridgeRecv(msg)").
(window as unknown as { __agentBridgeRecv: (msg: string) => void }).__agentBridgeRecv = (msg: string) => {
  try {
    const data = JSON.parse(msg) as unknown;
    // Forward the UI command to the worker (Pi RPC command).
    agentWorker.postMessage(data);
  } catch (err) {
    console.error("[pidroid:agent-only] __agentBridgeRecv parse error:", err);
  }
};

console.log("[pidroid:agent-only] agent worker spawned (Phase 6 Task 5c/5d)");
