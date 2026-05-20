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
 * ### __TAURI_INTERNALS__ gap — RESOLVED in 5c
 *
 * The agent-only WebView is a raw Android WebView, not a Wry-managed window.
 * Wry only injects __TAURI_INTERNALS__ into the main HTML document. As of
 * 5c, agent-only-entry.ts installs its own __TAURI_INTERNALS__ stub that
 * routes invoke() calls through TauriIpcBridge (see Step 4 of 5c above).
 * The agent worker's worker-tauri-proxy.ts forwards IPC to the page, and
 * attachWorkerTauriHost() (called in agent-only-entry.ts) relays the
 * responses back to the worker, matching the same pattern used in App.tsx.
 *
 * ## 5c: Tauri IPC bridge for the service WebView (implemented)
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
 *   4. When `TauriIpcBridge.invoke()` is called, it calls
 *      `Rust.ipc(MAIN_WEBVIEW_ID, tauri_localhost_url, message_json)` where `message_json`
 *      is a valid Tauri IPC message (cmd, callback=0, error=0, payload, __TAURI_INVOKE_KEY__).
 *      This routes through the main WebView's registered IPC handler, which processes the
 *      command and calls `window.__TAURI_INTERNALS__.runCallback(X, result)` on the MAIN
 *      WebView's JS context.
 *
 *   5. The result is relayed back to the service WebView:
 *      - `TauriIpcBridge` intercepts the callback by patching the main WebView's JS before
 *        making the call, reading the result, and calling
 *        `serviceWebView.evaluateJavascript("window.__tauriServiceCallback(callId, ok, json)")`.
 *
 *   NOTE: The main WebView's capabilities/default.json already grants `stronghold:default`,
 *   fs permissions, etc. for the "main" window — so routing through webview "0" with
 *   is_local=true inherits those permissions. No capability changes are needed for 5c.
 *
 * ## 5d: Reconnection logic (not yet implemented)
 * TODO(5d): Expose a "get existing session" Rust command so the UI reconnects on resume.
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
         * The webview ID wry assigns to the first (main) Wry-managed WebView.
         * wry's COUNTER starts at 0 and increments per-WebView; the main app
         * WebView is always created first and receives ID "0".
         *
         * This is used by TauriIpcBridge to route IPC calls through the main
         * WebView's registered IPC handler (`Rust.ipc(MAIN_WEBVIEW_ID, url, msg)`).
         *
         * If Tauri ever changes how webview IDs are assigned, this constant must
         * be updated. The current behaviour is stable across Tauri 2.x / wry 0.55.
         */
        private const val MAIN_WEBVIEW_ID = "0"

        /**
         * The Tauri app origin URL used when routing IPC calls through the main
         * WebView's handler. The handler checks `is_local_url` using this value.
         */
        private const val TAURI_LOCALHOST_URL = "http://tauri.localhost/"

        /**
         * Monotonically increasing callback ID counter used by TauriIpcBridge
         * to allocate unique (callback, error) ID pairs for each IPC call.
         * Using a large starting value reduces the risk of colliding with the
         * main WebView's own callback IDs (which start at low numbers).
         */
        val nextCallbackId = java.util.concurrent.atomic.AtomicInteger(100_000)
    }

    // JNI function implemented in src-tauri/src/service_ipc.rs.
    // Returns the per-launch Tauri invoke key, stored in SERVICE_INVOKE_KEY
    // during lib.rs's setup hook.
    //
    // Returns an empty string if called before the Tauri app has fully
    // initialised (should not happen in practice — AgentService is started
    // from MainActivity which is only created after Tauri's setup hook runs).
    private external fun getServiceInvokeKey(): String

    private var agentWebView: WebView? = null
    private var windowManager: WindowManager? = null

    // Invoke key injected at page-load time. Set once in onWebViewReady() when
    // getServiceInvokeKey() returns a non-empty value.
    private var serviceInvokeKey: String = ""

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        MainWebViewHolder.setAgentService(this)
    }

    override fun onDestroy() {
        super.onDestroy()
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
            }
        }
        // START_STICKY: if the OS kills us, restart with null intent (re-promotes to fg)
        return START_STICKY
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
    // TauriIpcBridge (Phase 6 Task 5c)
    // -------------------------------------------------------------------------

    /**
     * JavascriptInterface installed as `window.__tauriBridge` on the service WebView.
     *
     * The `__TAURI_INTERNALS__` stub in agent-only-entry.ts calls
     * `window.__tauriBridge.invoke(callId, cmd, argsJson)` for every Tauri IPC
     * call the agent worker makes (via worker-tauri-proxy → page → this bridge).
     *
     * This bridge:
     *  1. Constructs a valid Tauri brownfield IPC message:
     *       { cmd, callback: 0, error: 0, payload, __TAURI_INVOKE_KEY__ }
     *     (callback/error 0 are unused placeholders — the Tauri invoke handler
     *     populates the response through the OwnedInvokeResponder path, not via
     *     runCallback.)
     *  2. Routes it through the MAIN WebView's registered IPC handler via
     *     `Rust.ipc(MAIN_WEBVIEW_ID, TAURI_LOCALHOST_URL, messageJson)`.
     *  3. Intercepts the response by injecting a one-shot JS patch into the MAIN
     *     WebView before the call, which reads `window.__TAURI_INTERNALS__.runCallback`.
     *  4. Delivers the response to the service WebView via evaluateJavascript:
     *       window.__tauriServiceCallback(callId, ok, resultJson)
     *
     * ## Thread safety
     * JavascriptInterface methods are called on a background thread. We jump back
     * to the main thread via `agentWebView.post { ... }` for evaluateJavascript.
     *
     * ## Why callback=0?
     * The Tauri IPC handler validates the invoke_key and then dispatches the command.
     * The response travels via the OwnedInvokeResponder registered in the Tauri
     * runtime's message_handler, which calls runCallback(callback_id, result) on the
     * MAIN WebView's JS context. We intercept this by temporarily patching the MAIN
     * WebView's __TAURI_INTERNALS__.runCallback before the call.
     *
     * This inner class accesses `agentWebView` and `serviceInvokeKey` from the outer
     * AgentService instance.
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

            // Build the Tauri IPC message body.
            // callback/error IDs are set to 0 — they are dummy placeholders.
            // The response comes back through the runCallback interception below.
            val callbackId = acquireCallbackId()
            val messageJson = buildIpcMessage(cmd, callbackId, argsJson)

            // Patch the main WebView's __TAURI_INTERNALS__.runCallback to
            // intercept this specific callback, then route the call.
            // All of this must happen on the main thread (WebView.evaluateJavascript
            // contract), so we post to the main WebView's handler.
            //
            // The patch is a one-shot: it wraps the real runCallback, intercepts
            // one call matching callbackId, then restores itself. If the callback
            // never fires (command error, no response) the patch stays in place but
            // causes no harm — the next call to runCallback for any other id passes
            // through to the real implementation.
            val serviceWebView = agentWebView ?: run {
                Log.e(TAG, "[pidroid:svc-ipc] invoke: service WebView is null, dropping callId=$callId")
                return
            }

            serviceWebView.post {
                // Step 1: Patch the main WebView's runCallback to intercept callbackId.
                // We inject JS that wraps __TAURI_INTERNALS__.runCallback.
                // When the intercepted callback fires, it:
                //   a) Restores the original runCallback.
                //   b) Calls window.__tauriServiceCallback(callId, true, resultJson) on
                //      the SERVICE WebView via evaluateJavascript.
                //   c) Falls through to the original for any non-intercepted ids.
                //
                // The patch is scoped to main webview via a unique sentinel key in
                // window.__tauriServiceCallbackPending to avoid collisions.
                val interceptJs = buildInterceptScript(callId, callbackId)

                // We need access to the main WebView to inject the patch. Since we
                // don't hold a direct reference, we use evaluateJavascript on the
                // main WebView via the Kotlin-side MainWebViewHolder singleton.
                val mainWv = MainWebViewHolder.get()
                if (mainWv == null) {
                    // Main WebView not yet available — deliver an error to JS.
                    Log.e(TAG, "[pidroid:svc-ipc] main WebView not available for callId=$callId")
                    serviceWebView.evaluateJavascript(
                        "window.__tauriServiceCallback(${escapeJsonString(callId)}, false, ${escapeJsonString("main WebView not available")})",
                        null,
                    )
                    return@post
                }

                // Inject the runCallback interceptor into the main WebView.
                mainWv.evaluateJavascript(interceptJs, null)

                // Step 2: Route the IPC message through the main WebView's
                // registered Rust IPC handler.
                Rust.ipc(MAIN_WEBVIEW_ID, TAURI_LOCALHOST_URL, messageJson)
                Log.d(TAG, "[pidroid:svc-ipc] Rust.ipc dispatched for callId=$callId cmd=$cmd")
            }
        }

        /**
         * Allocate a unique callback ID for the main WebView's runCallback
         * interception. Uses a simple atomic counter; safe for concurrent calls.
         */
        private fun acquireCallbackId(): Int =
            AgentService.nextCallbackId.getAndIncrement()

        /**
         * Build the Tauri brownfield IPC message JSON.
         *
         * Wire format (from tauri-2.x/scripts/ipc-protocol.js):
         * ```json
         * {
         *   "cmd": "<command>",
         *   "callback": <int>,
         *   "error": <int>,
         *   "payload": { ... args ... },
         *   "__TAURI_INVOKE_KEY__": "<key>"
         * }
         * ```
         *
         * callback and error share the same ID — the interceptor on the main
         * WebView handles both success and error cases by checking whether Tauri
         * called the callback or the error id.
         */
        private fun buildIpcMessage(cmd: String, callbackId: Int, argsJson: String): String {
            val argsValue = if (argsJson.isBlank() || argsJson == "null") "{}" else argsJson
            // error uses callbackId + 1 so we can distinguish ok/err
            val errorId = callbackId + 1
            return """{"cmd":${escapeJsonString(cmd)},"callback":$callbackId,"error":$errorId,"payload":$argsValue,"__TAURI_INVOKE_KEY__":${escapeJsonString(serviceInvokeKey)}}"""
        }

        /**
         * Build the JS snippet that patches `window.__TAURI_INTERNALS__.runCallback`
         * on the MAIN WebView to intercept a specific callback ID.
         *
         * When the intercepted ID fires:
         *   1. The patch is removed (one-shot).
         *   2. `window.__tauriServiceCallback(callId, ok, json)` is called on the
         *      SERVICE WebView via AgentService's evaluateJavascript.
         *
         * For any other callback ID the original runCallback is called normally
         * (pass-through), preserving the main app's IPC behaviour.
         */
        private fun buildInterceptScript(callId: String, callbackId: Int): String {
            val errorId = callbackId + 1
            val escapedCallId = escapeJsonString(callId)
            return """
(function() {
  var internals = window.__TAURI_INTERNALS__;
  if (!internals) return;
  var origRunCallback = internals.runCallback;
  function intercepted(id, data) {
    if (id === $callbackId || id === $errorId) {
      // Restore original immediately so subsequent calls are unaffected.
      internals.runCallback = origRunCallback;
      // Deliver result to AgentService via the JavascriptInterface registered
      // on the main WebView as window.__pidroidServiceIpcBridge.
      var bridge = window.__pidroidServiceIpcBridge;
      if (bridge) {
        bridge.onResult($escapedCallId, id === $callbackId, JSON.stringify(data));
      }
    } else {
      origRunCallback.call(internals, id, data);
    }
  }
  internals.runCallback = intercepted;
})();
""".trim()
        }
    }


    // -------------------------------------------------------------------------
    // Main WebView result relay
    // -------------------------------------------------------------------------

    /**
     * Called by the main WebView's JS `window.__pidroidServiceIpcResult(callId, ok, json)`
     * (registered as `window.__pidroidServiceIpcBridge` on the MAIN WebView by MainActivity).
     *
     * This method is NOT a JavascriptInterface — it is called from Kotlin directly
     * by `MainWebViewHolder.onServiceIpcResult(callId, ok, json)`, which is invoked
     * from the `ServiceIpcResultBridge` JavascriptInterface on the main WebView.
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

    private fun buildNotification(): Notification {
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
            .setContentTitle("Pi agent")
            .setContentText("Running in background")
            .setSmallIcon(R.drawable.ic_agent_notification)
            .setContentIntent(tapPendingIntent)
            .setOngoing(true)          // persistent — user cannot dismiss
            .setSilent(true)           // no sound/vibration on update
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .build()
    }
}
