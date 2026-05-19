# Phase 6 Task 5 — Subtasks 5b/5c/5d/5e Design

> Written after landing 5a (commit `9a2476b`). Captures the full design for
> the remaining subtasks so future work can pick up without re-researching.

## Status

- [x] 5a: Foreground Service declaration + Kotlin stub — DONE (`9a2476b`)
- [ ] 5b: Hidden WebView in the Service
- [ ] 5c: UI ↔ Service IPC (Rust relay)
- [ ] 5d: Reconnection logic (UI re-attaches to existing Service)
- [ ] 5e: Notification UX (session name in notification)

---

## 5b — Hidden WebView in the Service

### What it does

`AgentService.onStartCommand()` creates an Android `WebView` instance, attaches
it to `WindowManager` (invisible, 1×1 px), and loads
`http://localhost:1420/agent-only.html` (the Vite dev server URL) or the
bundled `dist/agent-only.html` in release.

### New files needed

**`src/agent-only.html`** — minimal HTML, no React, no UI:

```html
<!DOCTYPE html>
<html>
  <head><meta charset="utf-8"></head>
  <body>
    <script type="module" src="/agent-only-entry.ts"></script>
  </body>
</html>
```

**`src/agent-only-entry.ts`** — boots only the agent worker:

```ts
// Import order matters — same as worker.ts preamble requirements
import "./stubs/process-shim";
import "./agent/worker-tauri-proxy";  // installs __TAURI_INTERNALS__ stub
// Then boot the worker
import { initWorker } from "./agent/worker";
await initWorker();
```

Note: this page has NO `attachWorkerTauriHost()` because the worker is hosted
IN this page directly (not cross-origin). The `PiRpcServer` in the worker
needs a new transport that speaks through Tauri IPC rather than MessagePort.
See 5c.

**Vite config addition** — add `agent-only.html` as a second entry point:

```ts
// vite.config.ts
build: {
  rollupOptions: {
    input: {
      main: 'index.html',
      agentOnly: 'agent-only.html',
    }
  }
}
```

### Kotlin additions to `AgentService.kt`

```kotlin
import android.webkit.WebView
import android.view.WindowManager
import android.graphics.PixelFormat

private lateinit var agentWebView: WebView

private fun createHiddenWebView() {
    agentWebView = WebView(applicationContext).apply {
        settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            // OPFS (origin private file system) requires these:
            databaseEnabled = true
            allowFileAccess = false
        }
    }

    val params = WindowManager.LayoutParams(
        1, 1,  // 1×1 px — invisible but attached
        WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
        WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE,
        PixelFormat.TRANSLUCENT,
    )
    val wm = getSystemService(WINDOW_SERVICE) as WindowManager
    wm.addView(agentWebView, params)
    agentWebView.loadUrl("http://localhost:1420/agent-only.html")
}
```

**Note:** `TYPE_APPLICATION_OVERLAY` requires `SYSTEM_ALERT_WINDOW` permission
(must be declared in manifest AND granted at runtime via
`Settings.ACTION_MANAGE_OVERLAY_PERMISSION`). This is a UX friction point.
**Alternative:** Use `TYPE_APPLICATION` if we can share a `WindowToken` with
MainActivity. This is the cleaner path — investigate whether Tauri's
`WindowManager` token is accessible from a non-Activity context. If not,
`TYPE_APPLICATION_OVERLAY` + `SYSTEM_ALERT_WINDOW` is the fallback.

---

## 5c — UI ↔ Service IPC (Rust relay)

### Problem

Today the UI and Agent Worker communicate via an in-process `MessageChannel`
(the `RpcClientPort` interface in `src/pi-rpc/client.ts`). When the Agent moves
to a Service WebView, there's no shared memory — they're in different WebViews.

### Solution: Rust-mediated relay via Tauri IPC

Two new Tauri commands in `src-tauri/src/agent_bridge.rs`:

```
agent_send(msg: String) → ()
  UI → Rust → Agent WebView
  Rust evaluates JS in the agent WebView: agentWebView.evaluateJavascript(
    "window.__agentBridgeRecv(" + escape(msg) + ")", null)

agent_recv(msg: String) → ()  [called BY the agent WebView, not the UI]
  Agent → Rust → UI WebView
  Rust emits a Tauri event "agent_bridge_msg" to the UI WebView window.
```

The Rust side needs handles to both WebViews. Tauri 2's `AppHandle` can emit
events to specific windows by label. The agent WebView would be created with
a stable window label (`"agent-worker"` or similar) so Rust can target it.

**JS shim in `agent-only.html`:**

```ts
// Replaces the MessagePort transport
import { invoke, listen } from "@tauri-apps/api/core";

const agentBridgePort: RpcClientPort = {
  postMessage(data) {
    // Agent → UI: fire-and-forget
    invoke("agent_recv", { msg: JSON.stringify(data) });
  },
  onmessage: null,
};

// UI → Agent: Rust calls window.__agentBridgeRecv(msg)
window.__agentBridgeRecv = (msg: string) => {
  agentBridgePort.onmessage?.({ data: JSON.parse(msg) });
};

// Boot PiRpcServer with bridge port instead of MessagePort
const server = new PiRpcServer(agentBridgePort, runtime);
```

**UI side changes (`src/App.tsx`):**

```ts
// When running in Service mode, replace the MessagePort with the bridge
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";

const serviceBridgePort: RpcClientPort = {
  postMessage(data) {
    invoke("agent_send", { msg: JSON.stringify(data) });
  },
  onmessage: null,
};

// Listen for events from Rust relay
await listen("agent_bridge_msg", (event) => {
  serviceBridgePort.onmessage?.({ data: JSON.parse(event.payload as string) });
});

// Replace the in-process worker port
piRpcClient.attach(serviceBridgePort);
```

### Rust additions

New file `src-tauri/src/agent_bridge.rs`:

```rust
// Two commands + AppHandle storage for targeting the agent WebView
#[tauri::command]
async fn agent_send(app: AppHandle, msg: String) -> Result<(), String> {
    // Forward msg to the agent WebView by evaluating JS
    // (requires Tauri's evaluate_script or emit_to("agent-worker"))
    app.emit_to("agent-worker", "agent_bridge_msg", msg)
       .map_err(|e| e.to_string())
}

#[tauri::command]
async fn agent_recv(app: AppHandle, msg: String) -> Result<(), String> {
    // Forward msg to the UI WebView (main window label "main")
    app.emit_to("main", "agent_bridge_msg", msg)
       .map_err(|e| e.to_string())
}
```

**Open question:** Tauri 2's `app.emit_to(label, ...)` targets windows by label.
The Service-hosted WebView is NOT a Tauri window (it's a raw Android WebView).
So `agent_send` can't use `emit_to` — it needs to call
`webView.evaluateJavascript(...)` via a Kotlin/Rust JNI boundary.

**Pragmatic approach:** register the Agent WebView as a Tauri window. This means
using Tauri's `WebviewWindowBuilder` from Kotlin instead of a raw Android
WebView. This is much cleaner but requires creating the Tauri window from a
Service context (non-Activity) — needs investigation.

---

## 5d — Reconnection Logic

### Flow

1. App launches (cold start): `startForegroundService(AgentService)` → Service
   creates the hidden WebView → agent boots → Service registers "agent is ready"
   state (e.g., via a Rust command `agent_service_ready(true)`).

2. UI foregrounds: `App.tsx` calls new Rust command `get_agent_service_status()`
   → returns `{ active: bool, sessionPath?: string }`.

3. If `active: true`:
   - UI skips creating a new Worker
   - UI calls `piRpcClient.attach(serviceBridgePort)` (the Tauri-IPC transport)
   - UI sends `{ type: "get_current_session" }` to get the last session state
   - PiRpcServer responds with a synthetic `session_switched` replay

4. If `active: false` (Service died): fall back to in-process Worker (existing
   behavior).

### PiRpcClient changes

The `attach()` TODO at `src/pi-rpc/client.ts:86` is the hook point. When
`attach()` is called with the service bridge port, pending in-flight commands
from the old transport are rejected immediately (the agent has a fresh session).
This is the correct behavior — on reconnect, the UI should re-query state, not
re-send stale commands.

New PiRpc command needed:
```ts
// Request server to replay boot-time events (bash_capabilities, session state)
| { id: string; type: "replay_boot_events" }
```

---

## 5e — Notification UX

Notification text should reflect current session name. The server emits
`session_info_changed` events when the name changes — the Service needs to
intercept these and update the notification.

In `agent-only.html` (or via the Rust relay), listen for `session_info_changed`
and call back to Kotlin to update the notification:

```ts
// In agent-only-entry.ts
server.addEventHandler((event) => {
  if (event.type === "session_info_changed" && event.name) {
    invoke("update_agent_notification", { sessionName: event.name });
  }
});
```

New Tauri command `update_agent_notification(sessionName: String)` calls back
into `AgentService.updateNotification(name)` via an Android Binder or a simple
Kotlin companion object with a WeakReference to the running service instance.

---

## Key open questions before 5b starts

1. **Service WebView creation context:** Android's `WebView` constructor requires
   an `Activity` context in most configurations. Using `applicationContext` may
   fail with `BadTokenException`. The `TYPE_APPLICATION_OVERLAY` workaround
   requires a user-granted permission. **Decision needed:** use a 1×1 visible
   Activity window instead of a pure Service WebView, or investigate whether
   Tauri 2's `WebviewWindowBuilder` can be invoked from a Service context.

2. **OPFS in the Agent WebView:** OPFS is origin-scoped. The agent WebView must
   load from the SAME origin as the UI WebView (same `localhost:1420` or same
   file:// origin) for the OPFS data to be shared. If they're different origins,
   the agent can't read session files written by the UI. This is likely fine
   since both load from `http://localhost:1420`, but needs to be verified.

3. **Tauri IPC in the non-Tauri WebView:** The agent WebView is a raw Android
   WebView, not injected by Wry. `__TAURI_INTERNALS__` won't be injected. The
   agent's `worker-tauri-proxy.ts` pattern (worker→main thread postMessage for
   IPC) may need to be adapted to this context. Alternatively, register the
   agent WebView as a proper Tauri WebView (window label "agent-worker") so it
   gets `__TAURI_INTERNALS__` for free.

4. **JSPI in the Service WebView:** WASM + JSPI requires the WebView to be in
   a context where `SharedArrayBuffer` and COOP/COEP headers apply. The Vite
   dev server serves these headers today; verify they reach the Service WebView.
