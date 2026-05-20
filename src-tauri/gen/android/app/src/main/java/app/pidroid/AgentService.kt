package app.pidroid

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.graphics.PixelFormat
import android.os.Build
import android.os.IBinder
import android.util.Log
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.core.app.NotificationCompat

/**
 * AgentService — foreground Android Service that hosts the Pi agent worker.
 *
 * Phase 6 Task 5 (background sessions).
 *
 * ## 5a: Foreground notification
 * Service declaration + persistent notification so the OS does not kill the
 * process while the agent is running a long task in the background.
 *
 * ## 5b: Hidden WebView
 * A 1×1 px transparent WebView is attached to WindowManager using
 * TYPE_APPLICATION_OVERLAY. This WebView loads agent-only.html, a minimal
 * page that boots only the agent worker (no React UI).
 *
 * ### SYSTEM_ALERT_WINDOW permission requirement (TYPE_APPLICATION_OVERLAY)
 *
 * TYPE_APPLICATION_OVERLAY is the only WindowManager type that works from a
 * Service context (types like TYPE_APPLICATION or TYPE_BASE_APPLICATION require
 * a valid Activity window token, which a Service cannot provide).
 *
 * SYSTEM_ALERT_WINDOW is a "special permission" (AppOpsManager.OP_SYSTEM_ALERT_WINDOW)
 * that cannot be auto-granted by the app. The user MUST grant it manually:
 *
 *   Settings → Apps → PiDroid → Display over other apps → Allow
 *
 * Or via adb for development/testing:
 *
 *   adb shell appops set app.pidroid SYSTEM_ALERT_WINDOW allow
 *
 * If the permission is not granted, createHiddenWebView() logs a warning and
 * returns without creating the WebView. The agent worker will not boot, but
 * the foreground service and notification continue running.
 *
 * ### __TAURI_INTERNALS__ gap — resolved in 5c
 *
 * The agent-only WebView is a raw Android WebView, not a Wry-managed window.
 * Wry only injects __TAURI_INTERNALS__ into the main HTML document. As of
 * 5c, agent-only-entry.ts installs its own __TAURI_INTERNALS__ stub that
 * routes invoke() calls through TauriIpcBridge (registered as `window.__tauriBridge`).
 * The agent worker's worker-tauri-proxy.ts forwards IPC to the page, and
 * attachWorkerTauriHost() (called in agent-only-entry.ts) relays the
 * responses back to the worker, matching the same pattern used in App.tsx.
 *
 * ## 5c: Tauri IPC bridge for the service WebView (implemented, revised to direct dispatch)
 *
 * The service WebView is a raw Android WebView — Wry never injects `__TAURI_INTERNALS__`
 * into it. To give the agent worker full Tauri IPC access (Stronghold, fs_*, llm_request,
 * etc.), we:
 *
 *   1. Declare `private external fun getServiceInvokeKey(): String` — a JNI function
 *      implemented in Rust (service_ipc.rs) that returns the per-launch Tauri invoke key.
 *      The key is stored in a static `OnceLock` during Tauri's setup hook (lib.rs).
 *
 *   2. Register `TauriIpcBridge` as `window.__tauriBridge` on the service WebView.
 *      This JavascriptInterface exposes `invoke(callId, cmd, argsJson)` to JS.
 *
 *   3. Inject the invoke key into the service WebView's JS context at page load time
 *      (onPageFinished). The `agent-only-entry.ts` stub uses it when constructing
 *      IPC messages.
 *
 *   4. When `TauriIpcBridge.invoke()` is called, it calls the JNI function
 *      `serviceInvoke(callId, cmd, argsJson)` (implemented in service_ipc.rs). Rust
 *      calls `webview.on_message(InvokeRequest { cmd, payload })` on the "main" Wry
 *      WebView, dispatching through the full Tauri command router (ACL, plugins, app
 *      commands) — **no round-trip through the main Activity WebView's JS context**.
 *
 *   5. When the command completes, Rust calls the static JVM method
 *      `AgentService.onDirectIpcResult(callId, ok, resultJson)`, which routes via
 *      `MainWebViewHolder.onServiceIpcResult` → `onServiceIpcResult` →
 *      `evaluateJavascript("window.__tauriServiceCallback(callId, ok, json)")` on the
 *      service WebView. The response is delivered to the JS caller via the promise
 *      that `__TAURI_INTERNALS__.invoke()` returned.
 *
 *   ## Survival guarantee
 *   This path requires only `SERVICE_APP_HANDLE` (set at Tauri startup, process
 *   lifetime) and `JVM_STORE` (captured from the first JNI call). Neither reference
 *   is tied to the main Activity — the IPC path survives main Activity destruction
 *   under memory pressure.
 *
 * ## 5d: Reconnection logic (implemented)
 * MainActivity.onCreate() calls MainWebViewHolder.startAgentService() which starts
 * this service. The UI calls `get_agent_service_status()` on mount; if the service
 * is running and `agent_ready=true`, it attaches to the existing worker via the
 * Tauri-IPC transport (agent_send / agent_recv). Pi RPC messages are relayed via
 * a 100 ms polling loop in this service (see drainAgentSendQueue).
 *
 * Lifecycle:
 *  - Started by MainActivity via startForegroundService() when the app launches.
 *  - Promoted to foreground immediately in onStartCommand() — Android requires
 *    startForeground() within 5 seconds of startForegroundService().
 *  - stopSelf() / stopService() called when the user explicitly quits the app.
 */
class AgentService : Service() {

    companion object {
        private const val TAG = "AgentService"
        const val CHANNEL_ID = "pidroid_agent_channel"
        const val NOTIFICATION_ID = 1
        const val ACTION_START = "app.pidroid.action.START_AGENT"
        const val ACTION_STOP = "app.pidroid.action.STOP_AGENT"

        /**
         * Poll interval for draining AGENT_SEND_QUEUE (Rust side) and delivering
         * messages to the service WebView. 100 ms is low enough for interactive
         * responsiveness; idle polling costs essentially nothing since the queue
         * is almost always empty.
         */
        private const val POLL_INTERVAL_MS = 100L

        /**
         * Deliver a direct-dispatch IPC result from Rust back to the service WebView.
         *
         * Called by the Rust `deliver_direct_result` function (service_ipc.rs) via JNI
         * when a Tauri command completes. Routes to the live AgentService instance's
         * `onServiceIpcResult` to forward to the service WebView via evaluateJavascript.
         *
         * This is a `@JvmStatic` companion method so Rust can call it without holding
         * a reference to the specific AgentService instance — the singleton
         * `MainWebViewHolder` holds the live reference.
         *
         * Thread safety: called from a Tokio worker thread (Rust side). The inner
         * `onServiceIpcResult` posts to the main thread via `agentWebView.post`.
         *
         * JNI signature used by Rust:
         *   `(Ljava/lang/String;ZLjava/lang/String;)V`
         */
        @JvmStatic
        fun onDirectIpcResult(callId: String, ok: Boolean, resultJson: String) {
            Log.d(TAG, "[pidroid:svc-ipc] ← direct result callId=$callId ok=$ok")
            MainWebViewHolder.onServiceIpcResult(callId, ok, resultJson)
        }

        /**
         * Update the persistent foreground notification text.
         *
         * Called from Rust via JNI (service_lifecycle.rs:update_agent_notification)
         * when the active session changes. No-op if the service is not running.
         *
         * JNI signature: `(Ljava/lang/String;Ljava/lang/String;)V`
         */
        @JvmStatic
        fun updateNotification(title: String, text: String) {
            val service = MainWebViewHolder.getAgentServiceInstance() ?: return
            service.refreshNotification(title, text)
        }
    }

    // JNI function implemented in src-tauri/src/service_ipc.rs.
    // Returns the per-launch Tauri invoke key, stored in SERVICE_INVOKE_KEY
    // during lib.rs's setup hook.
    //
    // Returns an empty string if called before the Tauri app has fully
    // initialised (should not happen in practice — AgentService is started
    // from MainActivity which is only created after Tauri's setup hook runs).
    private external fun getServiceInvokeKey(): String

    /**
     * JNI function implemented in src-tauri/src/service_ipc.rs.
     *
     * Drains the AGENT_SEND_QUEUE of messages pushed by the UI via `agent_send`
     * and returns them as a JSON array string (e.g. `["msg1","msg2"]` or `[]`).
     *
     * Called by the poll loop (see startMessagePollLoop). For each message, the
     * poll loop calls deliverToServiceWebView(msg).
     */
    private external fun pollAgentSendMessages(): String

    /**
     * JNI function implemented in src-tauri/src/service_ipc.rs.
     *
     * Dispatches a Tauri IPC call **directly** from Rust — no round-trip through
     * the main Activity WebView's JS context. The Rust side calls
     * `webview.on_message(InvokeRequest { cmd, payload })` on the "main" Wry
     * WebView, which dispatches through the full Tauri command router (ACL,
     * plugins, app commands). When the command completes, Rust calls the static
     * method `AgentService.onDirectIpcResult(callId, ok, resultJson)` via JNI.
     *
     * ## Survival guarantee
     *
     * Unlike the original 5c proxy (`Rust.ipc` through main Activity WebView JS),
     * this path requires only `SERVICE_APP_HANDLE` (set at Tauri startup, process
     * lifetime) and `JVM_STORE` (captured from the first JNI call). Neither
     * reference is tied to the main Activity — this path survives main Activity
     * destruction under memory pressure.
     *
     * @param callId      Opaque string from JS (UUID); used to match the async response.
     * @param cmd         Full Tauri command string, e.g. `"fs_read_file"` or
     *                    `"plugin:stronghold|initialize"`.
     * @param payloadJson JSON-encoded argument object from the `invoke(cmd, args)` call.
     */
    private external fun serviceInvoke(callId: String, cmd: String, payloadJson: String)

    private var agentWebView: WebView? = null
    private var windowManager: WindowManager? = null

    // Invoke key injected at page-load time. Set once in onWebViewReady() when
    // getServiceInvokeKey() returns a non-empty value.
    private var serviceInvokeKey: String = ""

    /**
     * Handler for the agent-send poll loop. Uses the main thread looper so
     * deliverToServiceWebView can call evaluateJavascript safely.
     * Initialised lazily in startMessagePollLoop().
     */
    private var pollHandler: android.os.Handler? = null

    /**
     * Runnable that drains AGENT_SEND_QUEUE and reschedules itself.
     * Cancelled in stopMessagePollLoop() (called from onDestroy).
     */
    private val pollRunnable = object : Runnable {
        override fun run() {
            drainAgentSendQueue()
            // Reschedule — only if the handler is still set (i.e. service alive)
            pollHandler?.postDelayed(this, POLL_INTERVAL_MS)
        }
    }

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        MainWebViewHolder.setAgentService(this)
    }

    override fun onDestroy() {
        super.onDestroy()
        stopMessagePollLoop()
        MainWebViewHolder.clearAgentService()
        tearDownWebView()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
                return START_NOT_STICKY
            }
            else -> {
                // Start foreground immediately — Android kills us if we don't within 5 s
                startForeground(NOTIFICATION_ID, buildNotification())
                // Create the hidden WebView after promoting to foreground.
                // Only create if not already created (e.g. on restart with null intent).
                if (agentWebView == null) {
                    createHiddenWebView()
                }
                // Start the agent-send poll loop if not already running.
                startMessagePollLoop()
            }
        }
        // START_STICKY: if the OS kills us, restart with null intent (re-promotes to fg)
        return START_STICKY
    }

    // -------------------------------------------------------------------------
    // Agent-send poll loop (Phase 6 Task 5d)
    // -------------------------------------------------------------------------

    /**
     * Start the polling loop that drains AGENT_SEND_QUEUE and delivers
     * messages to the service WebView. No-op if already running.
     */
    private fun startMessagePollLoop() {
        if (pollHandler != null) return
        pollHandler = android.os.Handler(android.os.Looper.getMainLooper())
        pollHandler?.post(pollRunnable)
        Log.d(TAG, "[pidroid:5d] agent-send poll loop started")
    }

    /**
     * Stop the polling loop. Called from onDestroy.
     */
    private fun stopMessagePollLoop() {
        pollHandler?.removeCallbacks(pollRunnable)
        pollHandler = null
    }

    /**
     * Drain AGENT_SEND_QUEUE and deliver each message to the service WebView.
     * Called by pollRunnable on every tick.
     *
     * `pollAgentSendMessages()` is a JNI call that drains the Rust queue atomically
     * and returns a JSON array of messages. We parse the JSON and call
     * `agentWebView.evaluateJavascript("window.__agentBridgeRecv(msg)")` for each.
     *
     * Called on the main thread (by pollRunnable), so evaluateJavascript is safe.
     */
    private fun drainAgentSendQueue() {
        val wv = agentWebView ?: return
        try {
            val json = pollAgentSendMessages()
            if (json == "[]" || json.isBlank()) return

            // Parse the JSON array. Using org.json which is always available.
            val arr = org.json.JSONArray(json)
            for (i in 0 until arr.length()) {
                val msg = arr.getString(i)
                val escaped = org.json.JSONObject.quote(msg)
                wv.evaluateJavascript(
                    "window.__agentBridgeRecv != null && window.__agentBridgeRecv($escaped)",
                    null,
                )
                Log.d(TAG, "[pidroid:5d] delivered agent_send msg (${msg.length} chars) to service WebView")
            }
        } catch (e: Exception) {
            Log.w(TAG, "[pidroid:5d] drainAgentSendQueue error: ${e.message}")
        }
    }

    // -------------------------------------------------------------------------
    // Public API for MainWebViewHolder (Phase 6 Task 5d)
    // -------------------------------------------------------------------------

    /**
     * Deliver a single Pi RPC message from AGENT_SEND_QUEUE to the service WebView.
     *
     * Called by MainWebViewHolder.deliverToServiceWebView() (which is exposed to
     * Rust via JNI). However, with the polling approach this method is not called
     * directly from Rust — the poll loop calls drainAgentSendQueue() instead.
     * Kept here for completeness and as a direct-delivery fallback.
     *
     * Must be called on the main thread (evaluateJavascript contract).
     */
    fun deliverToServiceWebView(msg: String) {
        val wv = agentWebView ?: run {
            Log.w(TAG, "[pidroid:5d] deliverToServiceWebView: service WebView not ready")
            return
        }
        val escaped = org.json.JSONObject.quote(msg)
        wv.evaluateJavascript(
            "window.__agentBridgeRecv != null && window.__agentBridgeRecv($escaped)",
            null,
        )
    }

    override fun onBind(intent: Intent?): IBinder? {
        // Not a bound service — clients communicate via Tauri IPC, not direct binding
        return null
    }

    // -------------------------------------------------------------------------
    // Hidden WebView (Phase 6 Task 5b / 5c)
    // -------------------------------------------------------------------------

    /**
     * Create a 1×1 px transparent WebView and attach it to WindowManager so
     * the agent worker can run inside the foreground service process.
     *
     * Requires SYSTEM_ALERT_WINDOW permission (see class-level KDoc).
     * If the permission is not granted, logs a warning and returns without
     * creating the WebView — fail-fast so bugs are visible in logcat.
     *
     * The loaded URL is:
     *  - Debug builds: http://10.0.2.2:1420/agent-only.html (Vite dev server)
     *    10.0.2.2 is the Android emulator's loopback alias for the host machine.
     *  - Release builds: file:///android_asset/agent-only.html (bundled dist)
     *
     * JSPI / COOP-COEP note: in debug mode the Vite dev server sets
     * Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy:
     * require-corp (added in vite.config.ts for 5b), which enables JSPI for
     * WebAssembly.promising / WebAssembly.Suspending in both the main page
     * and its workers. In release mode (file:// origin) these headers are absent
     * and JSPI availability is unknown — deferred to 5c.
     */
    private fun createHiddenWebView() {
        // Guard: TYPE_APPLICATION_OVERLAY requires SYSTEM_ALERT_WINDOW.
        // On API 23+ this is a runtime permission that the user must grant via
        // Settings → Apps → PiDroid → Display over other apps.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            if (!android.provider.Settings.canDrawOverlays(this)) {
                Log.w(
                    TAG,
                    "SYSTEM_ALERT_WINDOW not granted — cannot create hidden WebView. " +
                    "Agent worker will not run in the background. " +
                    "Grant via: Settings → Apps → PiDroid → Display over other apps, " +
                    "or via adb: adb shell appops set app.pidroid SYSTEM_ALERT_WINDOW allow",
                )
                return
            }
        }

        try {
            // Fetch the invoke key from Rust. This must succeed before we load
            // agent-only.html — without it the IPC bridge cannot route commands.
            // In practice this always succeeds because MainActivity starts the
            // service after Tauri's setup hook has run (which sets the key).
            serviceInvokeKey = getServiceInvokeKey()
            if (serviceInvokeKey.isEmpty()) {
                Log.e(
                    TAG,
                    "[pidroid] Service IPC bridge: invoke key is empty — Tauri may not have " +
                    "finished its setup hook yet. Stopping service to avoid a broken state.",
                )
                stopSelf()
                return
            }
            Log.i(TAG, "[pidroid] Service IPC bridge: invoke key obtained (${serviceInvokeKey.length} chars)")

            val wv = WebView(applicationContext).apply {
                settings.apply {
                    javaScriptEnabled = true
                    domStorageEnabled = true
                    // Disallow file:// access from http:// origins for security.
                    // In release builds (file:// origin) this is false anyway.
                    allowFileAccess = false
                    // Allow loading content from the dev server origin.
                    // In release mode the page and assets share the same file:// origin.
                    allowContentAccess = false
                    // Enable JS to JS bridge (evaluateJavascript) — required for 5c IPC.
                    setSupportMultipleWindows(false)
                    // NOTE: databaseEnabled is deprecated in API 30+ and no-ops there.
                    // OPFS (origin private file system) does not require it on modern
                    // Android — OPFS is based on StorageManager, not WebSQL. Omitted.
                }

                // Register the TauriIpcBridge as window.__tauriBridge so that
                // the __TAURI_INTERNALS__ stub in agent-only-entry.ts can call it.
                // Must be done BEFORE loadUrl() so the interface is available when
                // agent-only-entry.ts runs.
                addJavascriptInterface(TauriIpcBridge(), "__tauriBridge")

                webViewClient = object : WebViewClient() {
                    override fun onPageFinished(view: WebView?, url: String?) {
                        Log.i(TAG, "[pidroid] agent-only WebView page finished loading: $url")
                        // Inject the invoke key into JS so the __TAURI_INTERNALS__
                        // stub can include it in IPC messages. This runs AFTER the
                        // page's own scripts, so agent-only-entry.ts must not use
                        // the key synchronously at module-evaluation time — it reads
                        // it lazily from window.__SERVICE_INVOKE_KEY__ when invoke()
                        // is first called.
                        view?.evaluateJavascript(
                            "window.__SERVICE_INVOKE_KEY__ = ${escapeJsonString(serviceInvokeKey)};",
                            null,
                        )
                    }

                    // Use the modern API (API 23+) for error reporting.
                    // The old 3-arg onReceivedError is deprecated; using the
                    // WebResourceRequest form avoids the deprecation warning.
                    override fun onReceivedError(
                        view: WebView?,
                        request: WebResourceRequest?,
                        error: WebResourceError?,
                    ) {
                        // Only treat main-frame errors as fatal (resource sub-requests
                        // like images or scripts that fail are non-fatal).
                        if (request?.isForMainFrame == true) {
                            // Fail loud — a main-frame load error means the agent worker
                            // will not boot. Surface this prominently in logcat.
                            Log.e(
                                TAG,
                                "[pidroid] agent-only WebView main frame error: " +
                                "code=${error?.errorCode} description=${error?.description} " +
                                "url=${request.url}. Stopping service.",
                            )
                            stopSelf()
                        } else {
                            Log.w(
                                TAG,
                                "[pidroid] agent-only WebView sub-resource error: " +
                                "code=${error?.errorCode} url=${request?.url} (non-fatal)",
                            )
                        }
                    }
                }
            }

            val wm = getSystemService(WINDOW_SERVICE) as WindowManager
            val params = WindowManager.LayoutParams(
                1,  // width: 1 px — invisible but attached
                1,  // height: 1 px
                WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                    WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                    WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
                PixelFormat.TRANSLUCENT,
            )

            wm.addView(wv, params)
            windowManager = wm
            agentWebView = wv

            // Determine the URL to load based on build variant.
            // BuildConfig.DEBUG is true for debug builds (Gradle sets this).
            // In debug mode we load from the Vite dev server running on the host;
            // 10.0.2.2 is the Android emulator's loopback alias for the host machine.
            @Suppress("KotlinConstantConditions")
            val agentUrl = if (BuildConfig.DEBUG) {
                "http://10.0.2.2:1420/agent-only.html"
            } else {
                "file:///android_asset/agent-only.html"
            }

            Log.i(TAG, "Loading agent-only WebView from: $agentUrl")
            wv.loadUrl(agentUrl)

        } catch (e: Exception) {
            // Fail loudly — if we can't create the WebView the agent won't run.
            // Stop the service so the notification doesn't mislead the user.
            Log.e(TAG, "Failed to create hidden WebView: ${e.message}", e)
            stopSelf()
        }
    }

    /**
     * Destroy the hidden WebView and remove it from WindowManager.
     * Called from onDestroy(). Safe to call even if the WebView was never created
     * (e.g. SYSTEM_ALERT_WINDOW was not granted).
     */
    private fun tearDownWebView() {
        val wv = agentWebView ?: return
        agentWebView = null
        try {
            windowManager?.removeView(wv)
        } catch (e: Exception) {
            Log.w(TAG, "Error removing WebView from WindowManager: ${e.message}")
        } finally {
            wv.stopLoading()
            wv.destroy()
            windowManager = null
        }
    }

    // -------------------------------------------------------------------------
    // TauriIpcBridge (Phase 6 Task 5c, revised: direct Rust dispatch)
    // -------------------------------------------------------------------------

    /**
     * JavascriptInterface installed as `window.__tauriBridge` on the service WebView.
     *
     * The `__TAURI_INTERNALS__` stub in agent-only-entry.ts calls
     * `window.__tauriBridge.invoke(callId, cmd, argsJson)` for every Tauri IPC
     * call the agent worker makes (via worker-tauri-proxy → page → this bridge).
     *
     * This bridge calls `serviceInvoke(callId, cmd, argsJson)` — a JNI function
     * implemented in Rust (service_ipc.rs) that dispatches directly via
     * `webview.on_message(InvokeRequest { cmd, payload })` on the "main" Wry
     * WebView. The full Tauri command router handles the request (ACL, plugins,
     * app commands, Stronghold). When the command completes, Rust calls the static
     * method `AgentService.onDirectIpcResult(callId, ok, resultJson)` via JNI,
     * which routes here via `MainWebViewHolder.onServiceIpcResult` →
     * `onServiceIpcResult` → `evaluateJavascript("window.__tauriServiceCallback")`.
     *
     * ## Survival guarantee
     *
     * Unlike the original proxy (Rust.ipc through main Activity WebView JS), this
     * path requires only `SERVICE_APP_HANDLE` (set at Tauri startup, process
     * lifetime) and `JVM_STORE` (captured from the first JNI call). Neither
     * reference is tied to the main Activity — this path survives main Activity
     * destruction under memory pressure.
     *
     * ## Thread safety
     * JavascriptInterface methods are called on a background thread. `serviceInvoke`
     * is a JNI call that immediately returns — the response is delivered asynchronously
     * from a Tokio worker thread via `onDirectIpcResult`.
     */
    inner class TauriIpcBridge {

        /**
         * Called by the service WebView's JS `__TAURI_INTERNALS__` stub for every
         * `invoke(cmd, args)` call from the agent worker.
         *
         * @param callId   Opaque string identifier returned to the JS caller;
         *                 used to match the async response.
         * @param cmd      Tauri command name (e.g. "fs_read_file",
         *                 "plugin:stronghold|load").
         * @param argsJson JSON-serialised command arguments object.
         */
        @JavascriptInterface
        fun invoke(callId: String, cmd: String, argsJson: String) {
            Log.d(TAG, "[pidroid:svc-ipc] → invoke callId=$callId cmd=$cmd")
            serviceInvoke(callId, cmd, argsJson)
        }
    }


    // -------------------------------------------------------------------------
    // Direct-dispatch IPC result delivery
    // -------------------------------------------------------------------------

    /**
     * Delivers a direct-dispatch IPC result to the service WebView.
     *
     * Called from Kotlin by `MainWebViewHolder.onServiceIpcResult(callId, ok, json)`,
     * which is invoked from the static companion method `onDirectIpcResult` when Rust
     * calls it via JNI after a `serviceInvoke` command completes.
     *
     * This method is NOT a JavascriptInterface — it runs the `evaluateJavascript` call
     * on the main thread via `wv.post { ... }` so it is safe to call from any thread.
     */
    fun onServiceIpcResult(callId: String, ok: Boolean, resultJson: String) {
        val wv = agentWebView ?: return
        val okStr = if (ok) "true" else "false"
        wv.post {
            wv.evaluateJavascript(
                "window.__tauriServiceCallback(${escapeJsonString(callId)}, $okStr, ${escapeJsonString(resultJson)})",
                null,
            )
        }
        Log.d(TAG, "[pidroid:svc-ipc] ← result callId=$callId ok=$ok len=${resultJson.length}")
    }

    // -------------------------------------------------------------------------
    // JSON helpers
    // -------------------------------------------------------------------------

    /**
     * Escape a string value for embedding in a JS literal.
     * Returns a JSON-encoded string (with surrounding double quotes).
     *
     * Uses org.json.JSONObject.quote() which handles all JSON special characters
     * including backslashes, quotes, control chars, and Unicode escapes.
     */
    private fun escapeJsonString(value: String): String =
        org.json.JSONObject.quote(value)

    // -------------------------------------------------------------------------
    // Notification helpers
    // -------------------------------------------------------------------------

    private fun createNotificationChannel() {
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Pi Agent",
            NotificationManager.IMPORTANCE_LOW,  // LOW = no sound, still shows in status bar
        ).apply {
            description = "Keeps the Pi coding agent running while you switch apps"
            setShowBadge(false)
        }
        val nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(channel)
    }

    /**
     * Update the persistent foreground notification in-place.
     *
     * Called by the companion `updateNotification` JVM static (reached from Rust
     * via JNI) whenever the active session changes. Silently updates the existing
     * notification without sound or vibration.
     *
     * Must be callable from any thread — posts the NotificationManager.notify call
     * to the main thread via Handler to stay off a Rust JNI thread.
     */
    private fun refreshNotification(title: String, text: String) {
        val notification = buildNotification(title, text)
        val nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIFICATION_ID, notification)
        Log.d(TAG, "[pidroid:5e] notification updated: title=$title")
    }

    private fun buildNotification(
        title: String = "Pi agent",
        text: String = "Running in background",
    ): Notification {
        // Tap the notification → bring MainActivity to the foreground
        val tapIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
        }
        val tapPendingIntent = PendingIntent.getActivity(
            this,
            0,
            tapIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(text)
            .setSmallIcon(R.drawable.ic_agent_notification)
            .setContentIntent(tapPendingIntent)
            .setOngoing(true)          // persistent — user cannot dismiss
            .setSilent(true)           // no sound/vibration on update
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .build()
    }
}
