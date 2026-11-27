package app.pidroid

import android.content.Intent
import android.os.Bundle
import android.view.WindowManager
import app.pidroid.core.Native
import app.pidroid.lifecycle.UserStop
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

/**
 * The Flutter UI's host (J2: a `FragmentActivity`, so later tasks register Activity Result
 * launchers in [onCreate]). The UI reaches the Rust core through flutter_rust_bridge, which
 * attaches to the `App` that `Native.init` installed; this activity only tells the core the app
 * was opened and answers the `app.pidroid/host` channel.
 */
class MainActivity : FlutterFragmentActivity() {
    /** The route this activity was opened with ([EXTRA_ROUTE]), until Dart takes it. */
    private var route: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // No screenshots or recents thumbnails (the provider key field is in Flutter).
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        if (savedInstanceState == null) {
            route = intent.getStringExtra(EXTRA_ROUTE)
            // A recreated activity has a saved state, so the link recreates once.
            if (DebugHooks.isRecreateLink(intent)) recreate()
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (DebugHooks.isRecreateLink(intent)) recreate()
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, HOST_CHANNEL).setMethodCallHandler { call, result ->
            when (call.method) {
                "takeRoute" -> {
                    result.success(route)
                    route = null
                }
                else -> result.notImplemented()
            }
        }
    }

    override fun onResume() {
        super.onResume()
        // Opening the app undoes a user Stop (before the core unpauses).
        UserStop.clear(this)
        Native.appOpened()
    }

    companion object {
        /** The channel `ui/lib/host.dart` talks to. */
        const val HOST_CHANNEL = "app.pidroid/host"

        /** The route to open (`inbox` from an approval notification). */
        const val EXTRA_ROUTE = "app.pidroid.route"
    }
}
