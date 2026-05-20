package app.pidroid

import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import android.webkit.WebView

/**
 * Process-global singleton that holds a weak reference to the main Tauri WebView
 * and routes service IPC results back to the AgentService.
 *
 * Phase 6 Task 5c — Service WebView IPC bridge.
 * Phase 6 Task 5d — Service lifecycle helpers + agent send/recv relay.
 *
 * ## Why this singleton?
 *
 * AgentService needs to:
 *   1. Relay IPC results from Rust (delivered via `AgentService.onDirectIpcResult`)
 *      back to the service WebView's JS context.
 *   2. Deliver Pi RPC messages (from AGENT_SEND_QUEUE) to the service WebView.
 *
 * Both require access to the live AgentService instance. Since AgentService and
 * MainActivity are in the same process but different Android components,
 * a process-global singleton is the idiomatic way to share state between them.
 *
 * ## Threading
 *
 * `set()` is called from the main thread (onWebViewCreate in MainActivity).
 * `get()` is called from within a `.post { ... }` block, also on the main thread.
 * `onServiceIpcResult()` is called from `AgentService.onDirectIpcResult` on a
 * Tokio worker thread (via JNI); it posts to the service's handler via the
 * stored `AgentService` reference.
 *
 * ## Phase 6 Task 5d additions
 *
 * `startAgentService()`, `stopAgentService()`, `getAgentServiceRunning()` are
 * static JVM methods called from Rust via JNI (service_lifecycle.rs). They
 * require the application context, which is stored by MainActivity.
 *
 * `deliverToServiceWebView(msg)` is called by AgentService's poll loop to deliver
 * messages from AGENT_SEND_QUEUE to the service WebView.
 */
object MainWebViewHolder {

    private const val TAG = "MainWebViewHolder"

    /** The main Tauri WebView. Set once when MainActivity.onWebViewCreate() fires. */
    @Volatile
    private var mainWebView: WebView? = null

    /** The active AgentService. Set when AgentService is created; cleared on destroy. */
    @Volatile
    private var agentService: AgentService? = null

    /**
     * Application context stored by MainActivity.onCreate() so that service
     * lifecycle calls (startAgentService, stopAgentService, getAgentServiceRunning)
     * can be made from Rust via JNI without holding an Activity reference.
     * applicationContext has process lifetime and is safe to store statically.
     */
    @Volatile
    private var appContext: Context? = null

    fun set(wv: WebView) {
        mainWebView = wv
        Log.d(TAG, "[pidroid] MainWebViewHolder: main WebView registered")
    }

    fun get(): WebView? = mainWebView

    fun setAgentService(service: AgentService) {
        agentService = service
    }

    fun clearAgentService() {
        agentService = null
    }

    /**
     * Return the live AgentService instance, or null if the service is not running.
     *
     * Used by `AgentService.updateNotification` (companion method, called from Rust
     * via JNI) to reach the live service without holding a direct reference in Rust.
     */
    fun getAgentServiceInstance(): AgentService? = agentService

    /**
     * Store the application context so service lifecycle JNI calls can use it.
     * Called by MainActivity.onCreate(). applicationContext is a process singleton
     * and safe to hold beyond the Activity lifecycle.
     */
    fun setApplicationContext(ctx: Context) {
        appContext = ctx.applicationContext
    }

    // -------------------------------------------------------------------------
    // Phase 6 Task 5d — Service lifecycle static methods (called from Rust JNI)
    // -------------------------------------------------------------------------

    /**
     * Start AgentService as a foreground service.
     *
     * Called by Rust `jni_start_service()` in service_lifecycle.rs via JNI.
     * Requires appContext to be set (set by MainActivity.onCreate).
     */
    @JvmStatic
    fun startAgentService() {
        val ctx = appContext ?: run {
            Log.e(TAG, "[pidroid:lifecycle] startAgentService: appContext not set")
            return
        }
        val intent = Intent(ctx, AgentService::class.java).apply {
            action = AgentService.ACTION_START
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            ctx.startForegroundService(intent)
        } else {
            ctx.startService(intent)
        }
        Log.i(TAG, "[pidroid:lifecycle] startAgentService called")
    }

    /**
     * Stop AgentService.
     *
     * Called by Rust `jni_stop_service()` in service_lifecycle.rs via JNI.
     */
    @JvmStatic
    fun stopAgentService() {
        val ctx = appContext ?: run {
            Log.e(TAG, "[pidroid:lifecycle] stopAgentService: appContext not set")
            return
        }
        val intent = Intent(ctx, AgentService::class.java)
        ctx.stopService(intent)
        Log.i(TAG, "[pidroid:lifecycle] stopAgentService called")
    }

    /**
     * Returns true if AgentService is currently running.
     *
     * Called by Rust `jni_get_service_running()` in service_lifecycle.rs via JNI.
     *
     * Uses ActivityManager.getRunningServices() (deprecated in API 26+ for
     * third-party use, but reliable for the app's own services). The alternative
     * of checking a process-global flag is lighter but misses the case where the
     * OS killed the service without calling onDestroy().
     *
     * On API 26+ the method is limited to the calling app's own services, which
     * is exactly what we need.
     */
    @JvmStatic
    @Suppress("DEPRECATION")
    fun getAgentServiceRunning(): Boolean {
        val ctx = appContext ?: return false
        val am = ctx.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            ?: return false
        @Suppress("DEPRECATION")
        val services = am.getRunningServices(Int.MAX_VALUE) ?: return false
        val className = AgentService::class.java.name
        return services.any { it.service.className == className }
    }

    /**
     * Deliver a Pi RPC message from the Rust AGENT_SEND_QUEUE to the service WebView.
     *
     * Called by AgentService's poll loop (which calls `pollAgentSendMessages` JNI
     * export, drains the messages, then calls this method for each one). Runs
     * `window.__agentBridgeRecv(msg)` in the service WebView's JS context.
     *
     * Must be called on the main thread. AgentService's poll loop uses `.post`
     * to ensure UI thread execution.
     */
    @JvmStatic
    fun deliverToServiceWebView(msg: String) {
        val svc = agentService ?: run {
            Log.w(TAG, "[pidroid:lifecycle] deliverToServiceWebView: no active AgentService")
            return
        }
        svc.deliverToServiceWebView(msg)
    }

    // -------------------------------------------------------------------------
    // Service IPC result relay (Phase 6 Task 5c)
    // -------------------------------------------------------------------------

    /**
     * Delivers a direct-dispatch IPC result to the active AgentService.
     *
     * Called by `AgentService.onDirectIpcResult` (invoked from Rust via JNI when a
     * `serviceInvoke` command completes). Routes the result to `AgentService.onServiceIpcResult`
     * which posts back to the main thread and calls evaluateJavascript on the service WebView.
     *
     * Runs on a Tokio worker thread; AgentService.onServiceIpcResult is responsible
     * for posting back to the UI thread.
     */
    fun onServiceIpcResult(callId: String, ok: Boolean, resultJson: String) {
        val svc = agentService
        if (svc == null) {
            Log.w(TAG, "[pidroid] ServiceIpcResult: no active AgentService for callId=$callId")
            return
        }
        svc.onServiceIpcResult(callId, ok, resultJson)
    }

}
