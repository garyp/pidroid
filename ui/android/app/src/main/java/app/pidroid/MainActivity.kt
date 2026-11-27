package app.pidroid

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.view.WindowManager
import android.util.Log
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import app.pidroid.core.Native
import app.pidroid.lifecycle.UserStop
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine

/**
 * The Flutter UI's host (J2: a `FragmentActivity`, so the system pickers are Activity Result
 * contracts registered in [onCreate]). The UI reaches the Rust core through flutter_rust_bridge,
 * which attaches to the `App` that `Native.init` installed; this activity tells the core the app
 * was opened and hands the Pigeon host API to [HostChannel]. It is also the share target
 * (`SEND`/`SEND_MULTIPLE` of any type, Task 11): [HostChannel.deliverShare] stages what another
 * app shares (F2) and routes it to the composer, where nothing is sent until the user taps Send.
 */
class MainActivity : FlutterFragmentActivity() {
    /** Exists before Flutter configures its engine, which may happen during `super.onCreate`. */
    private val host = HostChannel(this)

    private lateinit var askNotifications: ActivityResultLauncher<String>

    /** This activity asked for POST_NOTIFICATIONS once already (no repeat on every start). */
    private var askedNotifications = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // A share chooser starts only from a resumed activity (DeviceProvider).
        ResumedActivity.track(this)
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
        // The composer's attach button (Task 11): the photo picker, up to the 8-attachment cap,
        // and the document picker.
        host.pickMedia = registerForActivityResult(
            ActivityResultContracts.PickMultipleVisualMedia(Attachments.MAX_FILES),
            host::onAttachmentsPicked,
        )
        host.pickDocuments = registerForActivityResult(
            ActivityResultContracts.OpenMultipleDocuments(),
            host::onAttachmentsPicked,
        )
        askNotifications = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            Log.i("Pidroid", "POST_NOTIFICATIONS ${if (granted) "granted" else "refused"}")
        }
        host.restore(savedInstanceState)
        if (savedInstanceState == null) {
            host.deliverIntentRoute(intent.getStringExtra(EXTRA_ROUTE))
            // Another app's share (SEND / SEND_MULTIPLE): staged, then the route `share:<json>`.
            host.deliverShare(intent)
            // A recreated activity has a saved state, so the link recreates once.
            if (DebugHooks.isRecreateLink(intent)) recreate()
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        host.deliverIntentRoute(intent.getStringExtra(EXTRA_ROUTE))
        host.deliverShare(intent)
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

    /**
     * Asks for POST_NOTIFICATIONS (approval notifications) while it is not granted, once per
     * activity (J2); Android itself stops asking after two refusals.
     */
    override fun onStart() {
        super.onStart()
        if (!askedNotifications && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            askedNotifications = true
            askNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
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
        /**
         * The route to open: only `inbox` (an approval notification) and `chat:<id>` (an agent
         * notification) are accepted ([Routes.fromIntent]).
         */
        const val EXTRA_ROUTE = "app.pidroid.route"
    }
}
