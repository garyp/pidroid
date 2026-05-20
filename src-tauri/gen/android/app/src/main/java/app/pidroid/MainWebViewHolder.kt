package app.pidroid

import android.util.Log
import android.webkit.JavascriptInterface
import android.webkit.WebView

/**
 * Process-global singleton that holds a weak reference to the main Tauri WebView
 * and routes service IPC results back to the AgentService.
 *
 * Phase 6 Task 5c — Service WebView IPC bridge.
 *
 * ## Why this singleton?
 *
 * The TauriIpcBridge in AgentService needs to:
 *   1. Inject a runCallback interceptor JS into the MAIN WebView before routing
 *      an IPC call through `Rust.ipc(MAIN_WEBVIEW_ID, url, message)`.
 *   2. Receive the IPC result from the main WebView's JS context (where Tauri
 *      delivers callback results) and relay it back to the service WebView.
 *
 * Both steps require access to the main WebView. Since AgentService and
 * MainActivity are in the same process but different Android components,
 * a process-global singleton is the idiomatic way to share state between them.
 *
 * ## Threading
 *
 * `set()` is called from the main thread (onWebViewCreate in MainActivity).
 * `get()` is called from within a `.post { ... }` block, also on the main thread.
 * `onServiceIpcResult()` is called from ServiceIpcResultBridge which is a
 * JavascriptInterface method (background thread); it posts to the service's
 * handler via the stored `AgentService` reference.
 */
object MainWebViewHolder {

    private const val TAG = "MainWebViewHolder"

    /** The main Tauri WebView. Set once when MainActivity.onWebViewCreate() fires. */
    @Volatile
    private var mainWebView: WebView? = null

    /** The active AgentService. Set when AgentService is created; cleared on destroy. */
    @Volatile
    private var agentService: AgentService? = null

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
     * Called by `ServiceIpcResultBridge` (a JavascriptInterface on the MAIN WebView)
     * when `window.__pidroidServiceIpcResult(callId, ok, json)` fires in the main
     * WebView's JS context. Delivers the IPC result to the active AgentService.
     *
     * Runs on a JavascriptInterface background thread; AgentService.onServiceIpcResult
     * is responsible for posting back to the UI thread if needed.
     */
    fun onServiceIpcResult(callId: String, ok: Boolean, resultJson: String) {
        val svc = agentService
        if (svc == null) {
            Log.w(TAG, "[pidroid] ServiceIpcResult: no active AgentService for callId=$callId")
            return
        }
        svc.onServiceIpcResult(callId, ok, resultJson)
    }

    /**
     * JavascriptInterface registered on the MAIN WebView as `window.__pidroidServiceIpcBridge`.
     *
     * The TauriIpcBridge interceptor script calls:
     *   `window.__pidroidServiceIpcResult(callId, ok, json)`
     *
     * which arrives here via this interface, and is then relayed to the active
     * AgentService so it can deliver the result to the service WebView.
     */
    class ServiceIpcResultBridge {
        @JavascriptInterface
        fun onResult(callId: String, ok: Boolean, resultJson: String) {
            Log.d(TAG, "[pidroid:svc-ipc-relay] result callId=$callId ok=$ok")
            MainWebViewHolder.onServiceIpcResult(callId, ok, resultJson)
        }
    }
}
