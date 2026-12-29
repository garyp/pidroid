package app.pidroid

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.util.Log
import android.view.View
import android.view.ViewGroup
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import app.pidroid.core.Native
import app.pidroid.lifecycle.UserStop
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.android.FlutterView
import io.flutter.embedding.engine.FlutterEngine

/**
 * The Flutter UI's host (J2: a `FragmentActivity`, so the system pickers are Activity Result
 * contracts registered in [onCreate]). The UI reaches the Rust core through flutter_rust_bridge,
 * which attaches to the `App` that `Native.init` installed; this activity tells the core the app
 * was opened and hands the Pigeon host API to [HostChannel]. (Share-in from other apps is
 * deferred to after v1 by the owner; the composer's pickers stay.)
 */
class MainActivity : FlutterFragmentActivity() {
    /** Exists before Flutter configures its engine, which may happen during `super.onCreate`. */
    private val host = HostChannel(this, ::setCardShield)

    private lateinit var askNotifications: ActivityResultLauncher<String>

    /** This activity asked for POST_NOTIFICATIONS once already (no repeat on every start). */
    private var askedNotifications = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // A share chooser starts only from a resumed activity (DeviceProvider).
        ResumedActivity.track(this)
        // Registered on every create, before STARTED, so a picker's answer reaches a recreated
        // activity too (J2, J3).
        host.pickTree = registerForActivityResult(ActivityResultContracts.OpenDocumentTree(), host::onTreePicked)
        host.createExport = registerForActivityResult(
            ActivityResultContracts.CreateDocument("application/octet-stream"),
            host::onExportTarget,
        )
        host.openBackup = registerForActivityResult(ActivityResultContracts.OpenDocument(), host::onBackupPicked)
        // A conversation's Markdown export (plan 2f Task 5): Save as Markdown….
        host.createMarkdown = registerForActivityResult(
            ActivityResultContracts.CreateDocument(HostChannel.MARKDOWN),
            host::onSaveTarget,
        )
        // The composer's attach button (Task 11): the photo picker, up to the platform's own limit
        // (`MediaStore.getPickImagesMaxLimit`, which it shows), and the document picker.
        host.pickMedia = registerForActivityResult(
            ActivityResultContracts.PickMultipleVisualMedia(),
            host::onAttachmentsPicked,
        )
        host.pickDocuments = registerForActivityResult(
            ActivityResultContracts.OpenMultipleDocuments(),
            host::onAttachmentsPicked,
        )
        // Settings → Skills → Import: one file.
        host.openDocument = registerForActivityResult(ActivityResultContracts.OpenDocument()) {
            host.onAttachmentsPicked(listOfNotNull(it))
        }
        // Anytype's approval screen (Anytype phase): for a result, so Anytype sees the caller.
        host.approveAnytype = registerForActivityResult(
            ActivityResultContracts.StartActivityForResult(),
            host::onAnytypeApproval,
        )
        // Settings → Device access (Phase 6b, P21): Android's dialog, after PiDroid's disclosure.
        host.askPermission = registerForActivityResult(ActivityResultContracts.RequestPermission(), host::onPermissionAnswer)
        askNotifications = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            Log.i("Pidroid", "POST_NOTIFICATIONS ${if (granted) "granted" else "refused"}")
        }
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
        // The debug build's test channel (the UI journeys); nothing in the device build.
        DebugHooks.configureEngine(this, flutterEngine.dartExecutor.binaryMessenger)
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

    /**
     * The overlay shield (W3 C3, Decision 15): while [on], the Flutter view drops a touch that
     * passed through another app's window, wholly or partly ([View.setFilterTouchesWhenObscured]),
     * and this window hides other apps' overlays ([android.view.Window.setHideOverlayWindows],
     * under `HIDE_OVERLAY_WINDOWS`). Dart's `CardShield` turns it on while a trusted card or a
     * Settings page that grants something shows, and off after; the chat never grants anything,
     * so it is not filtered (D15). Main thread.
     */
    fun setCardShield(on: Boolean) {
        // Both the Flutter view and the content root, which filters every touch to its children:
        // the filter holds even before the Flutter view exists, and an off call clears every
        // view an on call set.
        flutterView(window.decorView)?.filterTouchesWhenObscured = on
        findViewById<View>(android.R.id.content)?.filterTouchesWhenObscured = on
        window.setHideOverlayWindows(on)
    }

    private fun flutterView(view: View): FlutterView? {
        if (view is FlutterView) return view
        if (view is ViewGroup) {
            for (i in 0 until view.childCount) {
                flutterView(view.getChildAt(i))?.let { return it }
            }
        }
        return null
    }

    companion object {
        /**
         * The route to open: only `inbox` (an approval notification) and `chat:<id>` (an agent
         * notification) are accepted ([Routes.fromIntent]).
         */
        const val EXTRA_ROUTE = "app.pidroid.route"
    }
}
