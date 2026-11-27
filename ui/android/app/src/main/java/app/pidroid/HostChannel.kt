package app.pidroid

import android.app.Activity
import android.content.Context
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import android.provider.OpenableColumns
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
 * That route has no other source: an intent's route is only ever `inbox` or `chat:<id>` ([deliverIntentRoute]),
 * and `exportTo` writes only to the URI the save picker returned ([exportTarget], [Routes]).
 */
class HostChannel(private val activity: Activity) {
    /** For blocking work: outlives a destroyed activity. */
    private val app: Context get() = activity.applicationContext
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

    /**
     * The save target this activity's save picker returned, until an export to it is attempted
     * or discarded; the only URI `exportTo` writes to. Kept in the saved state.
     */
    private var exportTarget: String? = null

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

    /** Restores [exportTarget] from [saved] (`MainActivity.onCreate`). */
    fun restore(saved: Bundle?) {
        exportTarget = saved?.getString(STATE_EXPORT_TARGET)
    }

    /** Saves [exportTarget] (`MainActivity.onSaveInstanceState`). */
    fun save(out: Bundle) {
        exportTarget?.let { out.putString(STATE_EXPORT_TARGET, it) }
    }

    /** An intent's route ([MainActivity.EXTRA_ROUTE]): only `inbox` and `chat:<id>` are accepted ([Routes.fromIntent]). */
    fun deliverIntentRoute(raw: String?) {
        val r = Routes.fromIntent(raw)
        if (r == null) {
            if (raw != null) Log.w(TAG, "host: ignored an intent route")
            return
        }
        deliverRoute(r)
    }

    /** Delivers [r] to Dart: pushed if Dart already took its start route, else kept for [takeRoute]. */
    private fun deliverRoute(r: String) {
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
            "folders" -> offMain(result) { SafTrees.all(app).keys.toList() }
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
                if (pass == null || !Routes.isPickedTarget(uri, exportTarget)) {
                    return result.error("host", "Choose where to save the backup with Export… first.", null)
                }
                // One attempt per pick: a failed export picks again.
                exportTarget = null
                offMain(result) { export(Uri.parse(uri), pass) }
            }
            "exportTargetName" -> {
                val uri = call.argument<String>("uri")
                if (!Routes.isPickedTarget(uri, exportTarget)) return result.error("host", "Not the chosen backup file.", null)
                offMain(result) { displayName(Uri.parse(uri)) }
            }
            "discardExportTarget" -> {
                val uri = call.argument<String>("uri")
                if (!Routes.isPickedTarget(uri, exportTarget)) return result.success(null)
                exportTarget = null
                // The save picker created an empty file; the user cancelled the export.
                offMain(result) { Backup.discard(app, Uri.parse(uri)) }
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
            val added = SafTrees.add(app, uri)
            val out = JSONObject(Native.addSharedTree(added.name))
            // Only a new registration is undone; a re-pick leaves the registered tree alone.
            if (added.fresh && out.has("error")) SafTrees.forget(app, added.name)
            failure(out)?.let { throw HostFailure(it) }
            added.name
        }
    }

    /** `CreateDocument`'s answer: the save target, or `null` when cancelled. */
    fun onExportTarget(uri: Uri?) {
        val result = pendingExport
        pendingExport = null
        // A non-content URI is never a target (Routes.isPickedTarget refuses it anyway).
        exportTarget = uri?.toString()?.takeIf { it.startsWith("content://") }
        when {
            result != null -> result.success(uri?.toString())
            // The process died while the picker was up: Backup resumes with this target.
            exportTarget != null -> deliverRoute(Routes.EXPORT_PREFIX + exportTarget)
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
            val copy = Backup.stageRestore(app, uri)
            Restore.begin(app, copy)
            null
        }
    }

    /** Revokes the tree's grants in Rust, then unregisters it (only if Rust could revoke). */
    private fun forgetTree(name: String): Any? {
        val out = JSONObject(Native.forgetSharedTree(name))
        failure(out)?.let { throw HostFailure(it) }
        SafTrees.forget(app, name)
        return null
    }

    /** The save target's display name, for the passphrase dialog. */
    private fun displayName(uri: Uri): String? = try {
        app.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        }
    } catch (e: Exception) {
        Log.w(TAG, "host: naming $uri: $e")
        null
    }

    private fun export(uri: Uri, pass: String): String {
        // Backup.export deletes the target on any failure (the save picker's empty file too).
        val out = Backup.export(app, uri, pass)
        failure(out)?.let { throw HostFailure(it) }
        val n = (out.optJSONArray("databases")?.length() ?: 0) + out.optLong("files")
        return "Saved: $n files, ${Formatter.formatShortFileSize(app, out.optLong("bytes"))}"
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
            } catch (e: BackupException) {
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
        private const val STATE_EXPORT_TARGET = "app.pidroid.host.exportTarget"

        /** The core JSON's readable failure (`message`, else `error`), or null when it succeeded. */
        fun failure(o: JSONObject): String? =
            if (o.has("error")) o.optString("message").ifEmpty { o.optString("error") } else null
    }
}
