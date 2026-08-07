package app.pidroid

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.util.Log
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import java.io.File

/**
 * MainActivity — captures `pidroid://` deep-link VIEW intents and delivers them
 * to the WebView via a CustomEvent, bypassing tao's crashing JNI path.
 *
 * ## Background
 *
 * tao 0.35.2 panics with `NullPtr("get_object_class")` in `ndk_glue.rs` whenever
 * an `android.intent.action.VIEW` intent is processed — both on cold start (via
 * `onActivityCreate` → `handle_intent`) and while the app is running (via
 * `onNewIntent` → `handle_intent`). The upstream issue is tracked at
 * tauri-apps/tao#1217 and is **not fixed** in any released version as of 2026-05-19.
 *
 * ## How we bypass tao
 *
 * ### Cold start (onCreate)
 *
 * tao's `onActivityCreate` calls `handle_intent(env, activity.getIntent())`. If the
 * activity was launched with a VIEW intent, `handle_intent` panics. We prevent this
 * by replacing the activity's intent with a plain MAIN intent **before** calling
 * `super.onCreate(...)`. The VIEW intent data is saved in `pendingDeepLinkUri` and
 * replayed after the WebView is ready (via `__deepLinkBridge.notifyReady()`).
 *
 * After calling `super`, we restore the VIEW intent via `setIntent(viewIntent)` so
 * that standard Android APIs (e.g. `getIntent()`, `PluginManager.onNewIntent`) see
 * the correct intent for the rest of the lifecycle.
 *
 * ### Hot delivery (onNewIntent)
 *
 * The crash originates in `WryActivity.onNewIntent` → `Rust.onNewIntent(intent)` →
 * `ndk_glue::handle_intent`. We intercept VIEW intents and do NOT call
 * `super.onNewIntent()` for them, preventing the intent from reaching tao's JNI path.
 *
 * ## Delivery mechanism
 *
 * Once the WebView is available (via `onWebViewCreate`), we call
 * `webView.evaluateJavascript(...)` to dispatch a `pidroid-deep-link` CustomEvent
 * on `window`. The JS side (`src/lib/deep-link.ts`) listens for this event.
 *
 * The `__deepLinkBridge` JavascriptInterface provides a `notifyReady()` callback
 * so JS can signal it has registered a listener; at that point we replay any
 * cold-start URI that arrived before the WebView was ready.
 *
 * ## Coordination with tauri-plugin-deep-link
 *
 * The `<intent-filter>` for `pidroid://` in AndroidManifest.xml is still required
 * for Android to route VIEW intents to our activity. `tauri-plugin-deep-link` is
 * kept as a Cargo dep for its AndroidManifest merge, but its Rust `on_open_url`
 * callback is NOT registered on Android (see `src-tauri/src/deep_link.rs`).
 */
class MainActivity : TauriActivity() {

    companion object {
        /**
         * Current live MainActivity instance.
         * Set in onCreate, cleared in onDestroy. Volatile so JNI threads
         * see the latest value without a full synchronization barrier.
         */
        @Volatile
        private var instance: MainActivity? = null

        /**
         * Open the Android share sheet for the file at `path`.
         *
         * Called from Rust via JNI (`share_file` Tauri command). The share sheet
         * lets the user choose Gmail, Drive, Files, etc.
         *
         * The file is handed over as a `content://` URI from our FileProvider
         * (declared in AndroidManifest.xml, `exported="false"`), granted to the
         * chosen target for this one share via FLAG_GRANT_READ_URI_PERMISSION.
         *
         * Passing a URI rather than the file's text is what makes export work at
         * any session size: only the URI crosses the Binder transaction, so
         * there is no ~1 MB payload ceiling to trip over. See the `share` Rust
         * module docs for the crash this replaced.
         *
         * Safe to call from any thread (JNI calls arrive on a Tokio worker
         * thread): only `startActivity` is posted to the UI thread.
         *
         * @return false when the share could not even be attempted — no live
         *   Activity (the foreground service keeps the worker running while the
         *   Activity is destroyed, which is a designed state here), or the URI
         *   could not be minted. The caller reports that as a failed share
         *   rather than telling the user "shared" for a sheet that never opened.
         *   A true return means the chooser was dispatched, not that the user
         *   picked anything.
         */
        @JvmStatic
        fun shareFile(path: String, mimeType: String): Boolean {
            val activity = instance
            if (activity == null) {
                Log.w("PiDroid", "shareFile: no live Activity; share not attempted")
                return false
            }
            // Built here rather than inside the posted lambda so failures are
            // reportable: runOnUiThread is fire-and-forget, so anything thrown in
            // there can only be logged. getUriForFile does not need the UI thread.
            // The realistic failure is IllegalArgumentException when the path is
            // outside every configured FileProvider root.
            val chooser = try {
                // Defence in depth, not the load-bearing check: the provider is
                // scoped to <cacheDir>/exports by file_paths.xml, so a path
                // outside it cannot be minted into a URI even without this.
                // Canonicalise first so symlinks and .. cannot walk out.
                val file = File(path).canonicalFile
                val exportsRoot = File(activity.cacheDir, "exports").canonicalFile
                if (!file.path.startsWith(exportsRoot.path + File.separator)) {
                    Log.e("PiDroid", "shareFile: refusing a path outside the exports dir: $path")
                    return false
                }
                val uri = FileProvider.getUriForFile(
                    activity,
                    "${activity.packageName}.fileprovider",
                    file,
                )
                val sendIntent = Intent(Intent.ACTION_SEND).apply {
                    putExtra(Intent.EXTRA_STREAM, uri)
                    type = mimeType
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
                // The chooser is a separate activity that re-dispatches the
                // intent, so it needs the grant flag too.
                Intent.createChooser(sendIntent, "Share session").apply {
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
            } catch (t: Throwable) {
                Log.e("PiDroid", "shareFile: could not build a share intent for $path", t)
                return false
            }
            activity.runOnUiThread {
                // This runs on the main looper, so an escaping exception is an
                // uncaught exception and kills the app process — e.g.
                // ActivityNotFoundException when no target handles ACTION_SEND.
                // Not worth a crash; a failed sheet is a retryable no-op.
                try {
                    activity.startActivity(chooser)
                } catch (t: Throwable) {
                    Log.e("PiDroid", "shareFile: failed to open the share sheet", t)
                }
            }
            return true
        }
    }

    /** Reference captured in onWebViewCreate; null until the WebView is attached. */
    private var wv: WebView? = null

    /**
     * Cold-start URI: set when the activity is launched via a VIEW intent and the
     * WebView is not yet ready. Replayed in `DeepLinkBridge.notifyReady()`.
     */
    private var pendingDeepLinkUri: String? = null

    /**
     * Must be registered as a field (not from inside `onCreate`'s body) — the
     * Activity Result API requires `registerForActivityResult` to be called
     * before the Activity reaches STARTED, and a field initializer runs during
     * construction, well before `onCreate`.
     *
     * A denial is not an error — every notification-posting path already
     * degrades gracefully with the permission simply suppressing display,
     * not failing.
     *
     * On a GRANT, explicitly re-posts AgentService's foreground notification
     * if it's already running. This call is fire-and-forget relative to
     * `MainWebViewHolder.startAgentService()`, called synchronously right
     * after it in `onCreate` below — on a genuinely fresh install/`pm
     * clear`, AgentService's own `startForeground()` call (required within
     * 5s of `startForegroundService`) races this still-open dialog and can
     * lose, so its FIRST notification would otherwise silently never
     * display until some later event (a session-name change, or the next
     * app restart once the grant is already decided) happened to refresh
     * it. See `AgentService.repostCurrentNotification`'s doc comment.
     */
    private val requestNotificationPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            Log.d("PiDroid", "POST_NOTIFICATIONS permission ${if (granted) "granted" else "denied"}")
            if (granted) {
                AgentService.repostCurrentNotification()
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        instance = this
        enableEdgeToEdge()

        // Capture and neutralise a cold-start VIEW intent BEFORE calling super.
        //
        // tao's onActivityCreate calls handle_intent(env, activity.getIntent()).
        // If the activity was launched with ACTION_VIEW, handle_intent panics with
        // NullPtr("get_object_class"). We prevent this by temporarily replacing the
        // activity's intent with a harmless MAIN intent so tao sees it as a normal
        // launch. After super returns we restore the original intent.
        val originalIntent = intent
        val isViewIntent = originalIntent?.action == Intent.ACTION_VIEW
        if (isViewIntent) {
            val uri = originalIntent?.data?.toString()
            if (uri != null) {
                pendingDeepLinkUri = uri
            }
            // Replace with a plain launch intent so tao does not panic.
            val safeIntent = Intent(Intent.ACTION_MAIN)
            safeIntent.setClass(this, MainActivity::class.java)
            intent = safeIntent
        }

        super.onCreate(savedInstanceState)

        // Restore the original VIEW intent so the rest of the app (plugin managers,
        // PluginManager.onNewIntent etc.) sees the correct launch intent.
        if (isViewIntent) {
            setIntent(originalIntent)
        }

        // Request POST_NOTIFICATIONS if not already granted (API 33+, "dangerous"
        // permission -- denied by default). Both AgentService's persistent
        // foreground notification and the file-downloader plugin's UIDT job
        // notification depend on this; without it they silently never appear
        // even though the underlying foreground service / download job runs
        // fine (see AndroidManifest.xml's doc comment on the permission).
        // A no-op if already granted, and the system itself suppresses the
        // dialog after the user has denied it twice -- no extra bookkeeping
        // needed here.
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestNotificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }

        // Store the application context for service lifecycle JNI calls.
        // Must be done after super.onCreate() so applicationContext is valid.
        // Phase 6 Task 5d.
        MainWebViewHolder.setApplicationContext(applicationContext)

        // Start the foreground AgentService when the main Activity is created.
        // The service creates the hidden WebView and boots the agent worker so it
        // can survive the user backgrounding the app.
        //
        // startForegroundService is idempotent when the service is already running
        // (onStartCommand is called again but the service continues; the WebView is
        // only created once because createHiddenWebView() is guarded by agentWebView == null).
        //
        // Phase 6 Task 5d.
        MainWebViewHolder.startAgentService()
    }

    /**
     * Called by WryActivity after the WebView is created and attached.
     * We capture the reference here and register the JavascriptInterface.
     */
    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        wv = webView
        // Inject the JavascriptInterface so JS can call notifyReady().
        webView.addJavascriptInterface(DeepLinkBridge(), "__deepLinkBridge")
    }

    override fun onDestroy() {
        // Clear the static reference so shareFile() does not hold a stale
        // Activity reference after the Activity is destroyed.
        if (instance === this) instance = null
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        val uri = intent.data?.toString()
        if (intent.action == Intent.ACTION_VIEW && uri != null) {
            // CRITICAL: Do NOT call super.onNewIntent() for VIEW intents.
            //
            // The call chain is:
            //   TauriActivity.onNewIntent → WryActivity.onNewIntent → Rust.onNewIntent(intent)
            //     → ndk_glue::handle_intent → JNI get_object_class → NullPtr → PANIC
            //
            // By returning here without calling super, we prevent the crash entirely.
            // We do update the activity's intent so standard getIntent() callers see it.
            setIntent(intent)
            dispatchDeepLinkToWebView(uri)
        } else {
            // Non-VIEW intents are safe to forward to the normal Tauri/WryActivity path.
            super.onNewIntent(intent)
        }
    }

    /**
     * JavascriptInterface installed as `window.__deepLinkBridge`.
     *
     * JS calls `notifyReady()` once the `pidroid-deep-link` CustomEvent listener
     * is registered. At that point we replay any cold-start URI.
     *
     * This is an inner class so it can access `pendingDeepLinkUri` and `wv`.
     */
    inner class DeepLinkBridge {
        @JavascriptInterface
        fun notifyReady() {
            val uri = pendingDeepLinkUri ?: return
            pendingDeepLinkUri = null
            // evaluateJavascript must run on the UI thread.
            wv?.post {
                dispatchDeepLinkToWebView(uri)
            }
        }
    }

    /**
     * Dispatch a `pidroid-deep-link` CustomEvent to the WebView.
     *
     * Uses `org.json.JSONObject.quote` to safely escape the URI string inside
     * a JS literal (handles `&`, `?`, `=`, `#`, quotes, etc.).
     *
     * Must be called on the UI/main thread (WebView.evaluateJavascript contract).
     * For calls from DeepLinkBridge.notifyReady (JavascriptInterface thread), use
     * `wv?.post { dispatchDeepLinkToWebView(uri) }`.
     */
    private fun dispatchDeepLinkToWebView(uri: String) {
        val wv = this.wv ?: return
        val escaped = org.json.JSONObject.quote(uri)
        val js = "(function(){ window.dispatchEvent(new CustomEvent('pidroid-deep-link', { detail: $escaped })); })();"
        wv.evaluateJavascript(js, null)
    }
}
