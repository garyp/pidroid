// Agent-only entry point — loaded by AgentService's hidden WebView (Phase 6 Task 5b).
//
// This page has no React UI. Its sole purpose is to boot the agent worker so
// the Pi coding agent runs inside the Android foreground service and survives
// the user backgrounding the app.
//
// Import order matters — same preamble requirements as src/agent/worker.ts:
//   1. process-shim installs globalThis.process and window alias before any
//      import that reads process.* or window.*.
//   2. worker-tauri-proxy installs __TAURI_INTERNALS__ so @tauri-apps/api/core
//      invoke() works from this page's workers.
//
// Phase 5b NOTE: __TAURI_INTERNALS__ is NOT injected by Wry into a raw Android
// WebView created from a Service context (Wry only rewrites the main HTML
// document). The worker will attempt to use Stronghold and BashToolEnv via
// Tauri IPC during init; those calls will fail silently or throw until 5c
// wires a proper IPC bridge. Boot progress up to that failure is visible in
// logcat as "[pidroid] agent worker started" (printed before Stronghold init
// in worker.ts). The Stronghold failure will be logged as
// "[pidroid] agent worker initialization failed: ...".
//
// TODO(5c): Inject __TAURI_INTERNALS__ into this page (via evaluateJavascript
// from AgentService + JavascriptInterface relay to the Tauri Rust side) so
// Stronghold and BashToolEnv init succeed.
import "./stubs/process-shim";
import "./agent/worker-tauri-proxy";

// Boot the agent worker. The worker uses its own `self` as the RPC port, which
// means messages flow between the worker and THIS page. In 5b there is no UI to
// relay those messages to — the worker boots, fails on Stronghold IPC, and idles.
// In 5c, this page will relay worker ↔ Tauri IPC so the UI WebView can talk to
// the agent via the Rust bridge.
const agentWorker = new Worker(
  new URL("./agent/worker.ts", import.meta.url),
  { type: "module" },
);

agentWorker.addEventListener("error", (ev) => {
  console.error(
    "[pidroid:agent-only] agent worker error (5b — expected if Tauri IPC unavailable):",
    ev.message,
    ev,
  );
});

agentWorker.addEventListener("message", (ev) => {
  // In 5b: log any messages the worker sends (boot events, errors) so we can
  // verify boot progress via logcat / CDP without a UI listener.
  const data = ev.data as { type?: string };
  if (data && typeof data.type === "string") {
    console.log("[pidroid:agent-only] worker message type:", data.type);
  }
});

console.log("[pidroid:agent-only] agent worker spawned (Phase 6 Task 5b)");
