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
 * ### __TAURI_INTERNALS__ gap (5b limitation)
 *
 * The agent-only WebView is a raw Android WebView, not a Wry-managed window.
 * Wry only injects __TAURI_INTERNALS__ into the main HTML document. As a
 * result, the agent worker will fail during initialization when it tries to
 * call Stronghold or asset_serving via Tauri IPC. This is expected in 5b.
 *
 * TODO(5c): Inject __TAURI_INTERNALS__ into this WebView (via addJavascriptInterface
 * + evaluateJavascript relay) so Stronghold and BashToolEnv init succeed. At
 * that point the worker fully initializes and the IPC bridge to the UI can be
 * established.
 *
 * ## 5c: UI↔Agent IPC via Rust relay (not yet implemented)
 * TODO(5c): Route UI↔Agent messages through Tauri IPC (Rust mediates both WebViews).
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
    }

    private var agentWebView: WebView? = null
    private var windowManager: WindowManager? = null

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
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

    override fun onDestroy() {
        super.onDestroy()
        tearDownWebView()
    }

    // -------------------------------------------------------------------------
    // Hidden WebView (Phase 6 Task 5b)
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

                webViewClient = object : WebViewClient() {
                    override fun onPageFinished(view: WebView?, url: String?) {
                        Log.i(TAG, "agent-only WebView page finished loading: $url")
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
                                "agent-only WebView main frame error: " +
                                "code=${error?.errorCode} description=${error?.description} " +
                                "url=${request.url}. Stopping service.",
                            )
                            stopSelf()
                        } else {
                            Log.w(
                                TAG,
                                "agent-only WebView sub-resource error: " +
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
