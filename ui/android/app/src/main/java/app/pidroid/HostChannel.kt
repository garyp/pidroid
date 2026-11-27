package app.pidroid

import android.app.Activity
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import android.text.format.Formatter
import android.util.Log
import androidx.activity.result.ActivityResultLauncher
import app.pidroid.core.Native
import app.pidroid.restore.Restore
import app.pidroid.shared.SafTrees
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import org.json.JSONObject
import java.util.concurrent.Executors

/**
 * The `app.pidroid/host` channel (`ui/lib/host.dart`): routes, the `/shared` folders and
 * backup. Every `Native` call runs on one background executor and answers on the main thread.
 * A failure answers `error("host", <message>)`, the message being the core JSON's readable
 * `message` (else its `error`) or the exception's text; a picker the user backed out of answers
 * `error("cancelled", …)` (`pickExportTarget` answers `null`).
 *
 * The pickers are Activity Result contracts (J2) that [MainActivity] registers in `onCreate`
 * and hands over ([pickTree], [createExport], [openBackup]); their callbacks are [onTreePicked],
 * [onExportTarget] and [onBackupPicked]. The channel itself is attached to the engine's
 * messenger once Flutter configures it ([attach]).
 *
 * Export picks the save target first and only then asks for the passphrase (J3). If the save
 * picker answers a recreated activity (the process died meanwhile), no Dart call waits for it:
 * the target becomes the route `export:<uri>`, so Backup opens on the passphrase prompt for it.
 */
class HostChannel(private val activity: Activity) {
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()
    private var channel: MethodChannel? = null

    /** A route Dart has not taken yet. */
    private var route: String? = null

    /** Dart took its start route; later routes are pushed with the method `route`. */
    private var routeTaken = false

    // The Dart call each picker answers, while it is up.
    private var pendingTree: MethodChannel.Result? = null
    private var pendingExport: MethodChannel.Result? = null
    private var pendingRestore: MethodChannel.Result? = null

    lateinit var pickTree: ActivityResultLauncher<Uri?>
    lateinit var createExport: ActivityResultLauncher<String>
    lateinit var openBackup: ActivityResultLauncher<Array<String>>

    /** Answers the channel on [messenger] (the engine's). */
    fun attach(messenger: BinaryMessenger) {
        channel = MethodChannel(messenger, NAME).apply { setMethodCallHandler(::onCall) }
    }

    /** The engine is going away. */
    fun detach() {
        channel?.setMethodCallHandler(null)
        channel = null
        routeTaken = false
    }

    /** The activity is destroyed: no new work (a running call finishes). */
    fun close() {
        detach()
        worker.shutdown()
    }

    /** Delivers [r] to Dart: pushed if Dart already took its start route, else kept for [takeRoute]. */
    fun deliverRoute(r: String) {
        val ch = channel
        if (ch != null && routeTaken) ch.invokeMethod("route", r) else route = r
    }

    private fun onCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "takeRoute" -> {
                result.success(route)
                route = null
                routeTaken = true
            }
            "folders" -> offMain(result) { SafTrees.all(activity).keys.toList() }
            "pickFolder" -> if (open(result, pendingTree) { pickTree.launch(null) }) pendingTree = result
            "forgetFolder" -> {
                val name = call.argument<String>("name") ?: return result.error("host", "No folder name.", null)
                offMain(result) { forgetTree(name) }
            }
            "pickExportTarget" ->
                if (open(result, pendingExport) { createExport.launch(EXPORT_NAME) }) pendingExport = result
            "exportTo" -> {
                val uri = call.argument<String>("uri")
                val pass = call.argument<String>("passphrase")
                if (uri == null || pass == null) return result.error("host", "No backup target or passphrase.", null)
                offMain(result) { export(Uri.parse(uri), pass) }
            }
            "restoreBackup" ->
                if (open(result, pendingRestore) { openBackup.launch(arrayOf("*/*")) }) pendingRestore = result
            "processUptimeMs" -> result.success(SystemClock.elapsedRealtime() - Process.getStartElapsedRealtime())
            else -> result.notImplemented()
        }
    }

    /**
     * Opens a picker with [launch], unless the one [pending] answers is already up; on false,
     * [result] is answered. The answer comes later, through the launcher's callback.
     */
    private fun open(result: MethodChannel.Result, pending: MethodChannel.Result?, launch: () -> Unit): Boolean {
        if (pending != null) {
            result.error("host", "The picker is already open.", null)
            return false
        }
        return try {
            launch()
            true
        } catch (e: RuntimeException) {
            // E.g. ActivityNotFoundException: no app handles the picker.
            result.error("host", "Could not open the picker: ${e.message ?: e}", null)
            false
        }
    }

    /** `OpenDocumentTree`'s answer. */
    fun onTreePicked(uri: Uri?) {
        val result = pendingTree
        pendingTree = null
        if (result == null) {
            // The process died while the picker was up; the user can pick again.
            Log.i(TAG, "host: a folder pick with no caller, dropped")
            return
        }
        if (uri == null) return result.error("cancelled", "No folder picked.", null)
        offMain(result) {
            // Registered first (Kotlin names it), then granted read in Rust; without a running
            // agent the pick is undone.
            val added = SafTrees.add(activity, uri)
            val out = JSONObject(Native.addSharedTree(added.name))
            // Only a new registration is undone; a re-pick leaves the registered tree alone.
            if (added.fresh && out.has("error")) SafTrees.forget(activity, added.name)
            failure(out)?.let { throw HostFailure(it) }
            added.name
        }
    }

    /** `CreateDocument`'s answer: the save target, or `null` when cancelled. */
    fun onExportTarget(uri: Uri?) {
        val result = pendingExport
        pendingExport = null
        when {
            result != null -> result.success(uri?.toString())
            // The process died while the picker was up: Backup resumes with this target.
            uri != null -> deliverRoute("export:$uri")
        }
    }

    /** `OpenDocument`'s answer: stages the backup and hands over to `RestoreActivity` (this process exits). */
    fun onBackupPicked(uri: Uri?) {
        val result = pendingRestore
        pendingRestore = null
        if (result == null) {
            // Restoring starts only from a call the user just confirmed.
            Log.i(TAG, "host: a backup pick with no caller, dropped")
            return
        }
        if (uri == null) return result.error("cancelled", "No backup picked.", null)
        offMain(result) {
            val copy = Backup.stageRestore(activity, uri)
            Restore.begin(activity, copy)
            null
        }
    }

    /** Revokes the tree's grants in Rust, then unregisters it (only if Rust could revoke). */
    private fun forgetTree(name: String): Any? {
        val out = JSONObject(Native.forgetSharedTree(name))
        failure(out)?.let { throw HostFailure(it) }
        SafTrees.forget(activity, name)
        return null
    }

    private fun export(uri: Uri, pass: String): String {
        val out = Backup.export(activity, uri, pass)
        failure(out)?.let { throw HostFailure(it) }
        val n = (out.optJSONArray("databases")?.length() ?: 0) + out.optLong("files")
        return "Saved: $n files, ${Formatter.formatShortFileSize(activity, out.optLong("bytes"))}"
    }

    /** Runs the blocking [call] on the worker and answers [result] on the main thread. */
    private fun offMain(result: MethodChannel.Result, call: () -> Any?) {
        worker.execute {
            var value: Any? = null
            var error: String? = null
            try {
                value = call()
            } catch (e: HostFailure) {
                error = e.message
            } catch (e: Exception) {
                // E.g. a SecurityException from a picked URI: shown, never fatal.
                Log.w(TAG, "host: $e")
                error = e.message ?: e.toString()
            }
            val (v, err) = value to error
            main.post { if (err != null) result.error("host", err, null) else result.success(v) }
        }
    }

    /** A core failure whose message is for the user. */
    private class HostFailure(override val message: String) : Exception(message)

    companion object {
        /** The channel `ui/lib/host.dart` talks to. */
        const val NAME = "app.pidroid/host"

        /** The save picker's suggested name. */
        const val EXPORT_NAME = "pidroid-backup.age"

        private const val TAG = "Pidroid"

        /** The core JSON's readable failure (`message`, else `error`), or null when it succeeded. */
        fun failure(o: JSONObject): String? =
            if (o.has("error")) o.optString("message").ifEmpty { o.optString("error") } else null
    }
}
