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
import androidx.webkit.WebViewAssetLoader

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

        /**
         * Load the Rust shared library that backs this class's `external fun`
         * declarations, before any of them can be called.
         *
         * **Why this is needed even though it looks redundant.** Nothing in the
         * app's own Kotlin ever loaded `libpidroid_lib.so` — it was loaded as a
         * side effect of Tauri's *generated* activity code when `MainActivity`
         * started. In normal operation `AgentService` runs in the same process
         * and silently inherited that load, so the dependency was invisible.
         *
         * It stops being invisible the moment the service starts **without** the
         * activity, which is exactly what `START_STICKY` arranges: when the
         * process dies for any reason (an OS low-memory kill — the very thing
         * this foreground service exists to survive — or a native crash), Android
         * restarts the service alone in a fresh process. `onCreate` then called
         * [notifyServiceStarted] against an unresolved JNI symbol and died with:
         *
         * ```
         * java.lang.UnsatisfiedLinkError: No implementation found for void
         *   app.pidroid.AgentService.notifyServiceStarted() ... is the library
         *   loaded, e.g. System.loadLibrary?
         *     at app.pidroid.AgentService.onCreate(AgentService.kt:285)
         * ```
         *
         * Because START_STICKY keeps re-arming, that is a restart loop, not a
         * single failure. Observed on a Pixel 10 Pro on 2026-08-07, where a
         * native abort in the local-LLM engine killed the process and this
         * second crash followed 1.5 s later in a new one.
         *
         * `pidroid_lib` matches `[lib] name` in `src-tauri/Cargo.toml`.
         * `System.loadLibrary` is idempotent per class loader, so the common
         * case (activity already loaded it) is a no-op.
         */
        init {
            runCatching { System.loadLibrary("pidroid_lib") }
                .onFailure {
                    // Deliberately not rethrown: the JNI calls below will still
                    // fail, but the service can at least reach startForeground()
                    // and leave an attributed log line instead of an opaque
                    // UnsatisfiedLinkError from a class initializer.
                    Log.e(TAG, "could not load libpidroid_lib.so — JNI calls will fail", it)
                }
        }

        const val NOTIFICATION_ID = 1
        // This is the foreground-service ANCHOR notification (Android requires a
        // persistent notification for as long as the agent service runs). It is
        // NOT a per-conversation alert — the text is deliberately a generic,
        // tap-to-open action rather than the active session name, which users
        // mistook for "the agent has a message for you". Tapping it brings the
        // app (and its current conversation) to the foreground.
        private const val DEFAULT_NOTIFICATION_TITLE = "PiDroid agent"
        private const val DEFAULT_NOTIFICATION_TEXT = "Open current conversation"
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
            // Never let this throw back across the JNI boundary. The caller is a
            // Tokio worker thread, and a Java exception left pending when that
            // thread detaches is a process kill (see jni_util's module docs).
            //
            // This guards only the synchronous part — the null checks and the
            // wv.post() itself. The evaluateJavascript that the result actually
            // ends up in runs on a later looper turn and is guarded at its own
            // call site in onServiceIpcResult; a try here cannot reach it.
            try {
                MainWebViewHolder.onServiceIpcResult(callId, ok, resultJson)
            } catch (t: Throwable) {
                Log.e(TAG, "[pidroid:svc-ipc] failed to deliver result callId=$callId", t)
            }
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

        /**
         * Re-posts the current foreground notification if the service is
         * running — a no-op otherwise.
         *
         * Called from `MainActivity`'s `POST_NOTIFICATIONS` grant callback
         * (2026-08-07 notification-permission fix). `onCreate` starts this
         * service essentially immediately after `MainActivity` fires the
         * (fire-and-forget) permission request, so on a genuinely fresh
         * install/`pm clear`, `onStartCommand`'s initial `startForeground()`
         * call races the still-open permission dialog and can lose: the
         * FIRST notification then silently never displays, even though the
         * fix has "landed" — it would otherwise only self-heal on the next
         * `updateNotification` call (a session-name change) or the next app
         * restart (once the grant is already decided). Calling this the
         * moment the grant is confirmed closes that gap without waiting for
         * either.
         */
        @JvmStatic
        fun repostCurrentNotification() {
            val service = MainWebViewHolder.getAgentServiceInstance() ?: return
            service.refreshNotification(service.lastNotificationTitle, service.lastNotificationText)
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
     * Called from [onCreate] to notify Rust that AgentService is now running.
     * Sets `AGENT_SERVICE_RUNNING = true` in Rust and captures the JavaVM in
     * `JVM_STORE` so that Tauri commands such as `get_agent_service_status` and
     * `start_agent_service` can function immediately after app mount, before
     * [getServiceInvokeKey] is called.
     *
     * Also caches a JNI global reference to the `AgentService` class on the
     * Android main thread (where the app class loader is available), so that
     * `deliver_direct_result` can use it from Tokio threads later.
     */
    private external fun notifyServiceStarted()

    /**
     * JNI function implemented in src-tauri/src/service_ipc.rs.
     *
     * Called from [onDestroy] to notify Rust that AgentService is no longer
     * running. Clears `AGENT_SERVICE_RUNNING = false` in Rust.
     */
    private external fun notifyServiceStopped()

    private external fun notifyOverlayPermissionDenied()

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
        // Notify Rust that the service is running and capture the JVM early.
        // This sets AGENT_SERVICE_RUNNING = true and populates JVM_STORE so that
        // Tauri commands (get_agent_service_status, start_agent_service) work
        // immediately after app mount without hitting "JVM not yet initialised".
        notifyServiceStarted()
    }

    override fun onDestroy() {
        super.onDestroy()
        stopMessagePollLoop()
        // Notify Rust that the service stopped before clearing the agent service reference.
        // This clears AGENT_SERVICE_RUNNING so get_agent_service_status returns
        // running=false immediately.
        notifyServiceStopped()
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
     * The loaded URL is always:
     *   https://appassets.androidplatform.net/agent-only.html
     *
     * We use AndroidX's WebViewAssetLoader to serve agent-only.html and its
     * JS bundle from the APK's assets directory under a https:// origin. This
     * is necessary because:
     *   1. OPFS (navigator.storage.getDirectory) requires a secure context.
     *      file:// is NOT a secure context on Android WebView; https:// is.
     *   2. Workers spawned from file:// origins have restricted capabilities
     *      on some WebView versions; https:// workers work without restriction.
     *
     * agent-only.html and dist/assets/ are copied into the Android assets
     * directory by a post-build Vite plugin in vite.config.ts. The Vite build
     * uses base:"./" so all script paths are relative (./assets/agentOnly-HASH.js),
     * which resolves correctly from the https://appassets.androidplatform.net/
     * origin.
     *
     * JSPI note: JSPI (WebAssembly.promising) does not require COOP/COEP on
     * Android WebView 135+. The https:// origin satisfies the secure-context
     * requirement for both JSPI and OPFS.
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
                notifyOverlayPermissionDenied()
                return
            }
        }

        try {
            // Fetch the invoke key from Rust. Tauri's setup hook sets the key
            // before the event loop starts, but MainActivity.onCreate() may
            // start the service before the Tauri event loop has had a chance
            // to run the setup hook on its thread. Retry briefly to handle
            // this startup race rather than crashing with a stopSelf().
            //
            // In practice the key is available on the first or second attempt
            // because Tauri's setup runs within milliseconds of process start.
            serviceInvokeKey = getServiceInvokeKey()
            if (serviceInvokeKey.isEmpty()) {
                Log.w(
                    TAG,
                    "[pidroid] Service IPC bridge: invoke key not yet available — " +
                    "Tauri setup hook may still be running. Will retry in 300 ms.",
                )
                // Retry after a short delay on the main thread.
                // 300 ms is more than enough for the Tauri event loop to process
                // the setup hook and populate SERVICE_INVOKE_KEY.
                android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({
                    if (agentWebView == null) {
                        // Only retry if the WebView wasn't already created by a
                        // concurrent call (e.g. if onStartCommand fires twice).
                        createHiddenWebView()
                    }
                }, 300L)
                return
            }
            Log.i(TAG, "[pidroid] Service IPC bridge: invoke key obtained (${serviceInvokeKey.length} chars)")

            // WebViewAssetLoader serves the agent-only bundle from APK assets
            // under https://appassets.androidplatform.net/. Using https:// is
            // required for OPFS (secure context) and matches what we need for
            // JSPI on Android WebView.
            //
            // The assets are placed at:
            //   assets/agent-only.html        → served at /agent-only.html
            //   assets/assets/<hash>.js       → served at /assets/<hash>.js
            //
            // The Vite build uses base:"./" so agent-only.html references
            // ./assets/agentOnly-HASH.js (relative), which resolves to
            // https://appassets.androidplatform.net/assets/agentOnly-HASH.js.
            val assetLoader = WebViewAssetLoader.Builder()
                .setDomain("appassets.androidplatform.net")
                .addPathHandler("/", WebViewAssetLoader.AssetsPathHandler(applicationContext))
                .build()

            val wv = WebView(applicationContext).apply {
                settings.apply {
                    javaScriptEnabled = true
                    domStorageEnabled = true
                    // allowFileAccess is irrelevant for https:// origins, but keep
                    // false for defence-in-depth.
                    allowFileAccess = false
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
                    override fun shouldInterceptRequest(
                        view: WebView,
                        request: WebResourceRequest,
                    ): android.webkit.WebResourceResponse? {
                        // Serve all https://appassets.androidplatform.net/ requests
                        // from the APK assets directory via WebViewAssetLoader.
                        val response = assetLoader.shouldInterceptRequest(request.url)
                        // WebViewAssetLoader guesses MIME from the file extension and
                        // does not know .wasm, so it returns a generic type that
                        // WebAssembly.compileStreaming rejects. Force the exact type.
                        if (response != null && request.url.path?.endsWith(".wasm") == true) {
                            response.mimeType = "application/wasm"
                        }
                        return response
                    }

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

            // Always load agent-only.html via WebViewAssetLoader (Option C).
            //
            // We do NOT use the Vite dev server URL (http://10.0.2.2:1420) even
            // in debug builds, because `tauri android build --debug --apk` (the
            // test build command) builds a debug APK with no Vite dev server
            // running. The dev server is only present during `tauri android dev`,
            // which is an interactive development session — not the test build path.
            //
            // The Vite build (`npm run build`, called as beforeBuildCommand) produces
            // dist/agent-only.html with base:"./" so all script paths are relative
            // (./assets/agentOnly-HASH.js). A post-build Vite plugin copies
            // dist/agent-only.html + dist/assets/ to the Android assets directory
            // (src-tauri/gen/android/app/src/main/assets/), so they land in the
            // APK and are served by WebViewAssetLoader under
            // https://appassets.androidplatform.net/.
            //
            // https:// origin is required for OPFS (secure context requirement).
            //
            // Trade-off: agent-only-entry.ts is not hot-reloaded during `tauri
            // android dev`. Changes to it require a rebuild + reinstall. This is
            // acceptable because agent-only-entry.ts changes rarely.
            val agentUrl = "https://appassets.androidplatform.net/agent-only.html"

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
            // The try must be HERE, not around wv.post(): this body runs on a
            // later main-looper turn, on a stack no caller can catch from. And it
            // is a live race — tearDownWebView() nulls agentWebView and destroys
            // wv, so a result delivered concurrently captures a non-null wv,
            // posts, and then calls evaluateJavascript on a destroyed WebView.
            // That throws on the main looper, which is a process kill.
            try {
                wv.evaluateJavascript(
                    "window.__tauriServiceCallback(${escapeJsonString(callId)}, $okStr, ${escapeJsonString(resultJson)})",
                    null,
                )
            } catch (t: Throwable) {
                Log.e(TAG, "[pidroid:svc-ipc] evaluateJavascript failed callId=$callId", t)
            }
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
     * Tracks whatever `buildNotification`/`refreshNotification` last posted
     * with, so `repostCurrentNotification` (called from the
     * `POST_NOTIFICATIONS` grant callback) can re-post the SAME content
     * rather than reverting to the generic defaults. Starts at those same
     * defaults since a fresh instance's first `startForeground` call (in
     * `onStartCommand`) uses them too.
     */
    private var lastNotificationTitle: String = DEFAULT_NOTIFICATION_TITLE
    private var lastNotificationText: String = DEFAULT_NOTIFICATION_TEXT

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
        lastNotificationTitle = title
        lastNotificationText = text
        val notification = buildNotification(title, text)
        val nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIFICATION_ID, notification)
        Log.d(TAG, "[pidroid:5e] notification updated: title=$title text=$text")
    }

    private fun buildNotification(
        title: String = DEFAULT_NOTIFICATION_TITLE,
        text: String = DEFAULT_NOTIFICATION_TEXT,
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
