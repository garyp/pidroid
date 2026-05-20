// Agent-only entry point — loaded by AgentService's hidden WebView (Phase 6 Task 5b/5c).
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
// ## 5c IPC bridge flow
//
//   agent worker
//     → postMessage (worker-tauri-proxy)
//       → this page (message listener / attachWorkerTauriHost)
//         → window.__TAURI_INTERNALS__.invoke()  [our stub]
//           → window.__tauriBridge.invoke(callId, cmd, argsJson)  [Kotlin JavascriptInterface]
//             → Rust.ipc("0", "http://tauri.localhost/", messageJson)  [main WebView handler]
//               → Tauri command handler  [plugin:stronghold|*, fs_*, read_resource, …]
//                 → window.__pidroidServiceIpcBridge.onResult(callId, ok, json)  [main WebView JS → Kotlin]
//                   → AgentService.onServiceIpcResult()  [Kotlin]
//                     → window.__tauriServiceCallback(callId, ok, json)  [service WebView evaluateJavascript]
//                       → our __TAURI_INTERNALS__.invoke() Promise resolves / rejects
//                         → worker-tauri-host relays result back to worker
//                           → worker-tauri-proxy resolves the pending invoke

import "./stubs/process-shim";
import "./agent/service-tauri-internals";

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

agentWorker.addEventListener("message", (ev) => {
  const data = ev.data as { type?: string };
  if (data && typeof data.type === "string") {
    console.log("[pidroid:agent-only] worker message type:", data.type);
  }
});

console.log("[pidroid:agent-only] agent worker spawned (Phase 6 Task 5c)");
