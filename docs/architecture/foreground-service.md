# Android Foreground Service Architecture

The Android foreground `AgentService` keeps the Pi agent worker alive when the user backgrounds the app. Read this before touching `src-tauri/src/service_ipc.rs`, `src-tauri/src/service_lifecycle.rs`, or the Kotlin `AgentService`.

**Related docs:** `docs/architecture/security.md` (IPC security boundary), `docs/dev/test-infrastructure.md` (foreground-service spec).

---

## Why a Foreground Service at All

Android kills background processes aggressively. The Pi agent runs inside a Web Worker hosted by Wry's WebView, which lives in the main `MainActivity`. When the user presses Home, Android eventually destroys `MainActivity`. Without intervention, the in-flight agent session dies.

The fix: move the agent WebView into an Android `Service` declared with `FOREGROUND_SERVICE` and (for the WebView attachment) `SYSTEM_ALERT_WINDOW`. Services survive `Activity` destruction. The agent worker runs there; the `MainActivity` UI WebView connects to it via a Rust-mediated message relay.

---

## Component Map

```
┌── MainActivity (UI WebView) ──────────────────────────────────────────┐
│  React UI, Pi RPC client, App.tsx                                     │
│  Tauri IPC → Rust (service_lifecycle.rs: start/stop/status commands)  │
└────────────┬──────────────────────────────────────────────────────────┘
             │  agent_send (JS → Rust → AGENT_SEND_QUEUE)
             │  agent_bridge_msg Tauri event (Rust → JS listener)
             ▼
┌── Rust layer (service_ipc.rs + service_lifecycle.rs) ─────────────────┐
│  AGENT_SEND_QUEUE  (Mutex<Vec<String>>, polled by AgentService)       │
│  AGENT_SERVICE_RUNNING  (AtomicBool, set by notifyServiceStarted)     │
│  AGENT_WORKER_READY     (AtomicBool, set on "worker_ready" message)   │
│  SERVICE_INVOKE_KEY     (OnceLock<String>, per-launch Tauri key)      │
│  SERVICE_APP_HANDLE     (OnceLock<AppHandle>, process-lifetime)       │
│  JVM_STORE              (Mutex<Option<JvmPtr>>, captured at first JNI)│
└────────────┬──────────────────────────────────────────────────────────┘
             │  JNI: startAgentService / stopAgentService
             │  JNI: pollAgentSendMessages (100 ms timer)
             │  JNI: serviceInvoke (TauriIpcBridge → direct Rust dispatch)
             ▼
┌── AgentService (Kotlin, foreground service) ──────────────────────────┐
│  agentWebView: android.webkit.WebView (raw, NOT Wry-managed)          │
│  TauriIpcBridge: JavascriptInterface → serviceInvoke JNI export       │
│  loads: https://appassets.androidplatform.net/agent-only.html         │
│  Notification: persistent, updated via update_agent_notification      │
└───────────────────────────────────────────────────────────────────────┘
```

---

## Startup Sequence

```
1. MainActivity.onCreate()
   ├── calls MainWebViewHolder.startAgentService() directly from Kotlin
   │   (doesn't wait for JVM_STORE — service starts unconditionally)
   └── loads main UI WebView (Wry-managed, tauri.localhost)

2. AgentService.onCreate()
   ├── calls notifyServiceStarted() JNI export
   │   → sets AGENT_SERVICE_RUNNING = true
   │   → captures JVM_STORE (so lifecycle commands can call JNI immediately)
   │   → caches AGENT_SERVICE_CLASS global ref (avoids find_class on Tokio threads)
   ├── starts foreground notification
   └── calls getServiceInvokeKey() JNI export
       → retrieves SERVICE_INVOKE_KEY (set during Tauri setup hook in lib.rs)
       → injects key into agentWebView via evaluateJavascript

3. agentWebView loads agent-only.html
   ├── installs __TAURI_INTERNALS__ stub (service-tauri-internals.ts)
   │   (forwards every invoke() → TauriIpcBridge → serviceInvoke JNI → direct Rust dispatch)
   └── boots Pi agent worker (same worker.ts as the in-process path)
       → emits "worker_ready" Pi RPC message

4. AgentService → agent_recv Tauri command
   ├── detects "worker_ready" substring
   ├── sets AGENT_WORKER_READY = true
   └── emits "agent_bridge_msg" Tauri event to main window

5. App.tsx (UI)
   ├── polls get_agent_service_status until { running: true, agent_ready: true }
   └── switches from in-process worker to service relay path
       (uses agent_send / listen("agent_bridge_msg") instead of direct MessageChannel)
```

---

## The Direct Dispatch IPC Bridge

The service WebView is a raw Android `WebView`, not a Wry-managed window. Wry's `__TAURI_INTERNALS__` init script is never injected into it, so the worker cannot call Tauri commands normally.

**Solution:** `service-tauri-internals.ts` (loaded by `agent-only.html`) installs a `__TAURI_INTERNALS__` stub that routes every `invoke()` call through a `TauriIpcBridge` `JavascriptInterface`. The bridge calls `serviceInvoke(callId, cmd, payloadJson)` — a JNI `#[no_mangle]` export in `service_ipc.rs`. That function constructs a Tauri `InvokeRequest` and calls `webview.on_message()` directly on the main Wry WebView, routing through the full registered command handler and ACL without any round-trip through the Activity's JS.

Results flow back via `deliver_direct_result → JNI → AgentService.onDirectIpcResult → evaluateJavascript` on the service WebView.

**Why not the proxy approach?** An earlier design (`5c original`) routed calls through the main Activity WebView's JS via `Rust.ipc(...)`. When Android destroys the Activity under memory pressure while the service keeps running, the held reference to the Activity WebView becomes stale and the IPC bridge breaks silently. Direct dispatch requires only `SERVICE_APP_HANDLE` (set at Tauri setup, lives for the process lifetime) and `JVM_STORE` (captured at the first JNI call). Neither depends on the Activity being alive.

---

## UI Reconnect After Activity Destruction

If Android destroys and recreates `MainActivity` (e.g., after a configuration change or low-memory event):

1. `AgentService` is still running; `AGENT_SERVICE_RUNNING` remains true.
2. New `MainActivity` boots a fresh UI WebView.
3. App.tsx calls `get_agent_service_status()` at mount — reads Rust atomics, no JNI round-trip.
4. It sees `{ running: true, agent_ready: true }` and skips the in-process worker path.
5. It connects to the existing service relay (agent_send / agent_bridge_msg events).
6. The agent session resumes without interruption from the user's perspective.

---

## The `appassets.androidplatform.net` Scheme

The service WebView loads `agent-only.html` from `https://appassets.androidplatform.net/agent-only.html`. This scheme is Android's built-in mechanism for serving assets bundled in the APK via `WebView.setWebViewClient` + `shouldInterceptRequest`. Wry uses it for the main window too, but the service WebView sets it up independently using the same APK asset directory.

The scheme was chosen over a plain `file:///android_asset/` URL because modern WebViews restrict access to Web APIs (including `SharedArrayBuffer`, required for JSPI) on file: origins. The `appassets.androidplatform.net` https-like origin satisfies the secure-origin checks that `file:` fails.

The test harness identifies the service WebView by this URL when selecting which CDP target to connect to (see `tests/android/helpers/emulator.ts:forwardWebViewCdp`).

---

## SYSTEM_ALERT_WINDOW Dependency

The foreground service requires `SYSTEM_ALERT_WINDOW` to attach the agent WebView to `WindowManager` outside the Activity lifecycle. Without this permission the service cannot create the hidden WebView and `AGENT_WORKER_READY` is never set.

**What breaks when the permission is revoked:**
- `AgentService.onCreate()` still runs and `AGENT_SERVICE_RUNNING` is set.
- The WebView attachment fails silently.
- `AGENT_WORKER_READY` is never set.
- App.tsx's `waitForAgentReady` loop times out (15 s default).
- App.tsx falls back to the in-process worker path.

The app degrades gracefully: the in-process worker path works normally; sessions just stop surviving backgrounding. The permission requirement and grant procedure are documented in `docs/setup/foreground-service.md`.

---

## What the Notification Shows

`update_agent_notification(title, text)` updates the persistent foreground notification in-place (no sound or vibration). The title is typically the session name; the text is a short status line. This is called from App.tsx whenever the active session changes so the user can identify the running session from the notification shade.

The command is a no-op before the service has started (checked via `AGENT_SERVICE_CLASS` availability) so it is safe to call speculatively.
