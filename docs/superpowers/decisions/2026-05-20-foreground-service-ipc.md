# Decision: Foreground service IPC — JNI direct dispatch (not main-WebView proxy)

**Status:** Accepted (2026-05-20)
**Commits:** `f36e1f4` (proxy approach, superseded), `a84dcef` (JNI direct dispatch)
**Related files:** `src-tauri/android/AgentService.kt`, `src-tauri/src/service_ipc.rs`

## Context

Phase 6 Task 5c adds a foreground `AgentService` that hosts a background WebView running the Pi agent. The service-hosted WebView has no `__TAURI_INTERNALS__` — Wry only injects it into the main app WebView. The agent worker inside that service WebView needs to call Tauri commands (`fs_bridge`, `stronghold`, etc.) to do its work.

Two approaches were implemented and one was abandoned.

## Approach 1: Main-WebView proxy (implemented, then abandoned)

Route service-WebView `invoke()` calls through the main WebView's existing Wry connection:

```
service WebView JS → TauriIpcBridge (JavascriptInterface) → MainWebViewHolder (Kotlin)
  → main WebView's __TAURI_INTERNALS__ → Wry → Rust
  → result back through main WebView → ServiceIpcResultBridge → AgentService
  → evaluateJavascript on service WebView
```

**The fatal flaw:** this proxy requires the main WebView (and its hosting Activity) to be alive. Android can destroy the main Activity under background memory pressure while the foreground service continues running. When that happens, `MainWebViewHolder`'s reference to the main WebView becomes stale and the service's IPC breaks — even though the service process survives and the foreground notification remains visible.

For a "background session" feature, losing IPC when the user navigates away from the app defeats the entire purpose.

## Approach 2: JNI direct dispatch (chosen)

`AgentService`'s `TauriIpcBridge` JavascriptInterface forwards `invoke()` calls directly to a `serviceInvoke` JNI export in `src-tauri/src/service_ipc.rs`, which dispatches through Tauri's `invoke_handler` directly. Results return via JNI callback to `AgentService.onDirectIpcResult` without touching the main WebView at all.

The main Activity and its WebView are not in the call path. The service survives Activity destruction.

## Decision

Use JNI direct dispatch (`a84dcef`). The proxy was a reasonable first-cut but its Activity-lifecycle dependency makes it unsuitable for a background service. Direct JNI is slightly more complex to set up but the lifecycle correctness is worth it.

`MainWebViewHolder`'s `ServiceIpcResultBridge` JavascriptInterface was deleted in `a84dcef` as part of the cleanup.

## Consequences

**Positive:**
- Service IPC works even when Android has destroyed the main Activity.
- No round-trip through the main WebView's JS engine.
- Simpler message flow: Kotlin → JNI → Rust → JNI → Kotlin (no WebView JS intermediary).

**Negative:**
- JNI interop adds a thin layer of unsafe Rust. The `service_ipc.rs` module must be kept in sync with the invoke_handler registration in `lib.rs`.
- Harder to debug than a pure-JS proxy (requires logcat + JNI knowledge to trace).

## What this does NOT change

Desktop (non-Android) continues to use an in-process Worker connected via `MessagePort` — the service-mode boot path in `App.tsx` is conditional on `serviceMode === true`, which is only set on Android. The `ServiceRpcPortImpl` in `service-transport.ts` wraps the Tauri IPC for the service case; the Worker path is unchanged.
