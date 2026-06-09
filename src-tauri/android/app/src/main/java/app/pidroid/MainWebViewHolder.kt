package app.pidroid

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log

/**
 * Process-global singleton that routes service IPC results back to the AgentService
 * and exposes service lifecycle helpers called from Rust via JNI.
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
 * `onServiceIpcResult()` is called from `AgentService.onDirectIpcResult` on a
 * Tokio worker thread (via JNI); it posts to the service's handler via the
 * stored `AgentService` reference.
 *
 * ## Phase 6 Task 5d additions
 *
 * `startAgentService()`, `stopAgentService()` are static JVM methods called from
 * Rust via JNI (service_lifecycle.rs). They require the application context,
 * which is stored by MainActivity.
 *
 * `deliverToServiceWebView(msg)` is called by AgentService's poll loop to deliver
 * messages from AGENT_SEND_QUEUE to the service WebView.
 */
object MainWebViewHolder {

    private const val TAG = "MainWebViewHolder"

    /** The active AgentService. Set when AgentService is created; cleared on destroy. */
    @Volatile
    private var agentService: AgentService? = null

    /**
     * Application context stored by MainActivity.onCreate() so that service
     * lifecycle calls (startAgentService, stopAgentService) can be made from Rust
     * via JNI without holding an Activity reference.
     * applicationContext has process lifetime and is safe to store statically.
     */
    @Volatile
    private var appContext: Context? = null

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

    /**
     * Open the Android "Display over other apps" settings page for PiDroid.
     *
     * Called by Rust `open_overlay_settings` Tauri command via JNI. Fires the
     * `Settings.ACTION_MANAGE_OVERLAY_PERMISSION` intent targeted at this package,
     * taking the user directly to the toggle without navigating through App Info.
     *
     * FLAG_ACTIVITY_NEW_TASK is required when starting an activity from a non-activity
     * context (applicationContext is not an Activity).
     */
    @JvmStatic
    fun openOverlaySettings() {
        val ctx = appContext ?: run {
            Log.e(TAG, "[pidroid:lifecycle] openOverlaySettings: appContext not set")
            return
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            val intent = Intent(
                Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                Uri.parse("package:${ctx.packageName}"),
            ).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            ctx.startActivity(intent)
            Log.i(TAG, "[pidroid:lifecycle] openOverlaySettings: launched settings intent")
        }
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
