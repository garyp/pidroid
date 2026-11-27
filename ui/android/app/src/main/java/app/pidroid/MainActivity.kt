package app.pidroid

import android.content.Intent
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.result.contract.ActivityResultContracts
import app.pidroid.core.Native
import app.pidroid.lifecycle.UserStop
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine

/**
 * The Flutter UI's host (J2: a `FragmentActivity`, so the system pickers are Activity Result
 * contracts registered in [onCreate]). The UI reaches the Rust core through flutter_rust_bridge,
 * which attaches to the `App` that `Native.init` installed; this activity tells the core the app
 * was opened and hands the `app.pidroid/host` channel to [HostChannel].
 */
class MainActivity : FlutterFragmentActivity() {
    /** Exists before Flutter configures its engine, which may happen during `super.onCreate`. */
    private val host = HostChannel(this)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // No screenshots or recents thumbnails (the provider key and passphrase fields are in Flutter).
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        // Registered on every create, before STARTED, so a picker's answer reaches a recreated
        // activity too (J2, J3).
        host.pickTree = registerForActivityResult(ActivityResultContracts.OpenDocumentTree(), host::onTreePicked)
        host.createExport = registerForActivityResult(
            ActivityResultContracts.CreateDocument("application/octet-stream"),
            host::onExportTarget,
        )
        host.openBackup = registerForActivityResult(ActivityResultContracts.OpenDocument(), host::onBackupPicked)
        host.restore(savedInstanceState)
        if (savedInstanceState == null) {
            host.deliverIntentRoute(intent.getStringExtra(EXTRA_ROUTE))
            // A recreated activity has a saved state, so the link recreates once.
            if (DebugHooks.isRecreateLink(intent)) recreate()
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        host.deliverIntentRoute(intent.getStringExtra(EXTRA_ROUTE))
        if (DebugHooks.isRecreateLink(intent)) recreate()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        host.save(outState)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        host.attach(flutterEngine.dartExecutor.binaryMessenger)
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        host.detach()
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun onResume() {
        super.onResume()
        // Opening the app undoes a user Stop (before the core unpauses).
        UserStop.clear(this)
        Native.appOpened()
    }

    override fun onDestroy() {
        host.close()
        super.onDestroy()
    }

    companion object {
        /** The route to open: only `inbox` (from an approval notification) is accepted ([Routes]). */
        const val EXTRA_ROUTE = "app.pidroid.route"
    }
}
