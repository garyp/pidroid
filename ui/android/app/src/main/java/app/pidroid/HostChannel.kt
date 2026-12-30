package app.pidroid

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import android.provider.Settings
import android.provider.OpenableColumns
import android.text.format.Formatter
import android.util.Log
import androidx.activity.result.ActivityResult
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import app.pidroid.anytype.LibraryAnytypePort
import app.pidroid.core.Native
import app.pidroid.device.DeviceProvider
import app.pidroid.restore.Restore
import app.pidroid.shared.SafTrees
import app.pidroid.signin.SignInService
import app.pidroid.signin.SignInUrl
import io.flutter.plugin.common.BinaryMessenger
import org.json.JSONObject
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/**
 * The Pigeon host API ([PidroidHostApi], `ui/pigeons/host.dart`; upstream-android-flutter.md
 * §3.1): routes, the `/shared` folders, backup, attachments and conversation exports. The
 * blocking calls run on Pigeon's background task queue (`@TaskQueue`); a picker's answer is
 * staged or sent to the core on [worker] and answered on the main thread. A failure answers `FlutterError("host",
 * <message>)`, the message being the core JSON's readable `message` (else its `error`) or the
 * exception's text; a picker the user backed out of answers `FlutterError("cancelled", …)`
 * (`pickExportTarget` and `pickSaveTarget` answer `null`, `pickAttachments` an empty list).
 *
 * The pickers are Activity Result contracts (J2) that [MainActivity] registers in `onCreate`
 * and hands over ([pickTree], [createExport], [openBackup], [pickMedia], [pickDocuments],
 * [openDocument],
 * [createMarkdown], [approveAnytype] for Anytype's approval screen, and [askPermission] for
 * Settings → Device access); their callbacks are [onTreePicked], [onExportTarget],
 * [onBackupPicked], [onAttachmentsPicked], [onSaveTarget], [onAnytypeApproval] and
 * [onPermissionAnswer].
 * The API is set up on the engine's messenger once Flutter configures it ([attach]).
 *
 * Export picks the save target first and only then asks for the passphrase (J3). If the save
 * picker answers a recreated activity (the process died meanwhile), no Dart call waits for it:
 * the target becomes the route `export:<uri>`, so Backup opens on the passphrase prompt for it.
 * That route has no other source: an intent's route is only ever `inbox` or `chat:<id>`
 * ([deliverIntentRoute]), and `exportTo` writes only to the URI the save picker returned
 * ([exportTarget], [Routes]).
 *
 * A conversation's Markdown export (plan 2f Task 5) is staged by Rust in `cacheDir/export`;
 * `copyToTarget` and `shareFile` take only such a file ([ExportFiles.staged]), and
 * `copyToTarget` writes only to the URI the Markdown save picker just returned ([saveTarget]).
 */
class HostChannel(
    private val activity: Activity,
    /** Applies the overlay shield ([MainActivity.setCardShield]). */
    private val cardShield: (Boolean) -> Unit,
) : PidroidHostApi {
    /** For blocking work: outlives a destroyed activity. */
    private val app: Context get() = activity.applicationContext
    private val main = Handler(Looper.getMainLooper())

    /** A picker's follow-up (staging, a core call): no channel call, so no task queue of its own. */
    private val worker = Executors.newSingleThreadExecutor()

    /** Stages picked files: a long copy, which holds up nothing on [worker]. */
    private val stager = Executors.newSingleThreadExecutor()
    private var messenger: BinaryMessenger? = null
    private var events: PidroidHostEvents? = null

    /** A route Dart has not taken yet. */
    private var route: String? = null

    /** Dart took its start route; later routes are pushed through [PidroidHostEvents.route]. */
    private var routeTaken = false

    // The Dart call each picker answers, while it is up (main thread only).
    private var pendingTree: ((Result<String>) -> Unit)? = null
    private var pendingExport: ((Result<String?>) -> Unit)? = null
    private var pendingRestore: ((Result<Unit>) -> Unit)? = null
    private var pendingAttachments: ((Result<List<StagedFile>>) -> Unit)? = null
    private var pendingSave: ((Result<String?>) -> Unit)? = null
    private var pendingApprove: ((Result<Boolean>) -> Unit)? = null
    private var pendingPermission: ((Result<String>) -> Unit)? = null

    /** The permission [pendingPermission] asked for: its answer needs the rationale flag after. */
    private var pendingPermissionName: String? = null

    /** `shouldShowRequestPermissionRationale` for [pendingPermissionName] before its dialog was launched. */
    private var pendingRationaleBefore = false

    /** Guards [exportTarget], read on the task queue and written on the main thread. */
    private val lock = Any()

    /**
     * The save target this activity's save picker returned, until an export to it is attempted
     * or discarded; the only URI `exportTo` writes to. Kept in the saved state.
     */
    private var exportTarget: String? = null

    /**
     * The save target [pickSaveTarget]'s picker returned, until a copy to it is attempted; the
     * only URI `copyToTarget` writes to (guarded by [lock]). Not kept across a recreated
     * activity: the Dart call that asked for it is gone with the engine.
     */
    private var saveTarget: String? = null

    lateinit var pickTree: ActivityResultLauncher<Uri?>
    lateinit var createExport: ActivityResultLauncher<String>
    lateinit var openBackup: ActivityResultLauncher<Array<String>>
    lateinit var pickMedia: ActivityResultLauncher<PickVisualMediaRequest>
    lateinit var pickDocuments: ActivityResultLauncher<Array<String>>
    lateinit var openDocument: ActivityResultLauncher<Array<String>>
    lateinit var createMarkdown: ActivityResultLauncher<String>
    lateinit var approveAnytype: ActivityResultLauncher<Intent>
    lateinit var askPermission: ActivityResultLauncher<String>

    /** Serves the API on [messenger] (the engine's). */
    fun attach(messenger: BinaryMessenger) {
        this.messenger = messenger
        PidroidHostApi.setUp(messenger, this)
        events = PidroidHostEvents(messenger)
    }

    /** The engine is going away. */
    fun detach() {
        messenger?.let { PidroidHostApi.setUp(it, null) }
        messenger = null
        events = null
        routeTaken = false
    }

    /** The activity is destroyed: no new work (a running call finishes). */
    fun close() {
        detach()
        worker.shutdown()
        stager.shutdown()
    }

    /** Restores [exportTarget] from [saved] (`MainActivity.onCreate`). */
    fun restore(saved: Bundle?) {
        synchronized(lock) { exportTarget = saved?.getString(STATE_EXPORT_TARGET) }
    }

    /** Saves [exportTarget] (`MainActivity.onSaveInstanceState`). */
    fun save(out: Bundle) {
        synchronized(lock) { exportTarget }?.let { out.putString(STATE_EXPORT_TARGET, it) }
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
        val ev = events
        if (ev != null && routeTaken) ev.route(r) {} else route = r
    }

    override fun takeRoute(): String? {
        val r = route
        route = null
        routeTaken = true
        return r
    }

    override fun folders(): List<String> = host { SafTrees.all(app).keys.toList() }

    override fun pickFolder(callback: (Result<String>) -> Unit) {
        if (open(callback, pendingTree) { pickTree.launch(null) }) pendingTree = callback
    }

    override fun forgetFolder(name: String) = host { forgetTree(name) }

    override fun pickExportTarget(callback: (Result<String?>) -> Unit) {
        if (open(callback, pendingExport) { createExport.launch(EXPORT_NAME) }) pendingExport = callback
    }

    override fun exportTo(uri: String, passphrase: String, includeKeys: Boolean): String {
        synchronized(lock) {
            if (!Routes.isPickedTarget(uri, exportTarget)) throw failure("Choose where to save the backup with Export… first.")
            // One attempt per pick: a failed export picks again.
            exportTarget = null
        }
        return host { export(Uri.parse(uri), passphrase, includeKeys) }
    }

    override fun exportTargetName(uri: String): String? {
        synchronized(lock) { if (!Routes.isPickedTarget(uri, exportTarget)) throw failure("Not the chosen backup file.") }
        return host { displayName(Uri.parse(uri)) }
    }

    override fun discardExportTarget(uri: String) {
        synchronized(lock) {
            if (!Routes.isPickedTarget(uri, exportTarget)) return
            exportTarget = null
        }
        // The save picker created an empty file; the user cancelled the export.
        host { Backup.discard(app, Uri.parse(uri)) }
    }

    override fun restoreBackup(callback: (Result<Unit>) -> Unit) {
        if (open(callback, pendingRestore) { openBackup.launch(arrayOf("*/*")) }) pendingRestore = callback
    }

    override fun processUptimeMs(): Long = SystemClock.elapsedRealtime() - Process.getStartElapsedRealtime()

    override fun takeWhatsNew(): Boolean = WhatsNew.take(app)

    /** This build's `versionName` and `versionCode`, as `PackageManager` reports them (Settings → About). */
    override fun appVersion(): AppVersion {
        val info = activity.packageManager.getPackageInfo(activity.packageName, 0)
        return AppVersion(info.versionName ?: "", info.longVersionCode)
    }

    override fun pickAttachments(media: Boolean, callback: (Result<List<StagedFile>>) -> Unit) {
        val launch = {
            if (media) {
                pickMedia.launch(PickVisualMediaRequest.Builder().setMediaType(PickVisualMedia.ImageAndVideo).build())
            } else {
                pickDocuments.launch(arrayOf("*/*"))
            }
        }
        if (open(callback, pendingAttachments, launch)) pendingAttachments = callback
    }

    override fun pickDocument(callback: (Result<StagedFile?>) -> Unit) {
        // One picked-file request at a time, of either kind.
        val answer: (Result<List<StagedFile>>) -> Unit = { files -> callback(files.map { it.firstOrNull() }) }
        if (open(answer, pendingAttachments) { openDocument.launch(arrayOf("*/*")) }) pendingAttachments = answer
    }

    override fun pickSaveTarget(mime: String, suggestedName: String, callback: (Result<String?>) -> Unit) {
        // One contract per type, registered in onCreate: only Markdown exports so far.
        if (mime != MARKDOWN) return callback(Result.failure(failure("Unsupported type")))
        if (open(callback, pendingSave) { createMarkdown.launch(suggestedName) }) pendingSave = callback
    }

    override fun copyToTarget(uri: String, path: String) {
        synchronized(lock) {
            if (!Routes.isPickedTarget(uri, saveTarget)) throw failure("Choose where to save the file first.")
            // One attempt per pick.
            saveTarget = null
        }
        host { copy(path, Uri.parse(uri)) }
    }

    override fun shareFile(path: String, mime: String, subject: String?) = host {
        val file = ExportFiles.staged(app, path)
        val args = JSONObject().put("realPath", file.path).put("mime", mime).put("name", file.name)
        if (!subject.isNullOrEmpty()) args.put("subject", subject.take(MAX_SUBJECT))
        // The chooser starts only from the resumed activity, on this (main) thread.
        if (!ResumedActivity.start(DeviceProvider.buildShareIntent(app, args))) throw failure("Open PiDroid to share.")
    }

    /**
     * Provider sign-in (plan 2h Task 10): starts [SignInService], then opens [url] in a Custom
     * Tab of the browser that supports them (pinned to its package), or in the default browser
     * when none does. Runs on the main thread, from the
     * visible activity (a foreground service may only start from one). With no app to open
     * it, the service is stopped again and the error is `no_browser`.
     */
    override fun openSignIn(url: String, title: String) {
        // The build type decides, not the debuggable flag (W9, FT#15): only the debug build's hooks
        // allow the in-app mock's loopback page.
        if (!SignInUrl.allowed(url, DebugHooks.signInTestHosts)) throw failure("Not a sign-in address.")
        if (!ResumedActivity.any()) throw failure("Open PiDroid to sign in.")
        val uri = Uri.parse(url)
        try {
            SignInService.start(activity, title)
        } catch (e: RuntimeException) {
            throw failure("Could not start the sign-in service: ${e.message ?: e}")
        }
        try {
            val browser = CustomTabsClient.getPackageName(activity, null)
            if (browser != null) {
                // Pinned to that browser, so an app that handles the provider's links cannot
                // take the authorize URL (final review M2).
                val tab = CustomTabsIntent.Builder().build()
                tab.intent.setPackage(browser)
                tab.launchUrl(activity, uri)
            } else {
                activity.startActivity(
                    Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE),
                )
            }
        } catch (e: ActivityNotFoundException) {
            SignInService.stop(activity)
            throw FlutterError("no_browser", "no browser", null)
        } catch (e: RuntimeException) {
            SignInService.stop(activity)
            throw failure("Could not open the browser: ${e.message ?: e}")
        }
    }

    override fun endSignIn() = SignInService.stop(activity)

    /** The overlay shield, on or off (W3 C3); `CardShield` in Dart reference-counts it. */
    override fun setCardShield(on: Boolean) = cardShield(on)

    /**
     * Anytype's approval screen for [pkg] (`DESIGN` "Approval from trusted UI"): started for a
     * result with the bridge's options, which share PiDroid's identity (Anytype refuses a caller
     * that does not match it). Answers whether it returned `RESULT_OK`; Rust connects either way.
     */
    override fun anytypeApprove(pkg: String, callback: (Result<Boolean>) -> Unit) {
        if (pendingApprove != null) return callback(Result.failure(failure(ANYTYPE_APPROVAL_OPEN)))
        try {
            val port = LibraryAnytypePort(app, pkg, null)
            approveAnytype.launch(port.approvalIntent(), port.approvalOptions())
        } catch (e: RuntimeException) {
            // E.g. ActivityNotFoundException: no Anytype activity answers the approval action.
            Log.w(TAG, "host: Anytype approval for $pkg not opened: ${e.javaClass.simpleName}")
            return callback(Result.failure(failure(ANYTYPE_NOT_OPENED)))
        }
        pendingApprove = callback
    }

    /** `StartActivityForResult`'s answer to [anytypeApprove]. */
    fun onAnytypeApproval(result: ActivityResult) {
        val callback = pendingApprove
        pendingApprove = null
        if (callback == null) {
            // The process died while the screen was up; the server page connects again when opened.
            Log.i(TAG, "host: an Anytype approval with no caller, dropped")
            return
        }
        callback(Result.success(result.resultCode == Activity.RESULT_OK))
    }

    /**
     * Opens Anytype [pkg]: [kind] `launch` (its launch activity, `Open Anytype`) or `manage` (its
     * Connected apps, `Manage in Anytype`). Main thread, from the visible activity.
     */
    override fun anytypeOpen(pkg: String, kind: String) {
        val intent = when (kind) {
            "launch" -> app.packageManager.getLaunchIntentForPackage(pkg)
            "manage" -> Intent(Intent.ACTION_APPLICATION_PREFERENCES).setPackage(pkg)
            else -> null
        } ?: throw failure(ANYTYPE_NOT_OPENED)
        try {
            activity.startActivity(intent)
        } catch (e: RuntimeException) {
            Log.w(TAG, "host: Anytype $kind for $pkg not opened: ${e.javaClass.simpleName}")
            throw failure(ANYTYPE_NOT_OPENED)
        }
    }

    /** Whether runtime permission [name] is granted; [UNKNOWN_PERMISSION] for one the manifest does not request. */
    override fun permissionGranted(name: String): Boolean {
        knownPermission(name)
        return activity.checkSelfPermission(name) == PackageManager.PERMISSION_GRANTED
    }

    /**
     * Android's dialog for runtime permission [name] (Settings → Device access, after PiDroid's
     * disclosure, P21): answers [permissionAnswer]'s `granted`, `denied` or `blocked`. A name the
     * manifest does not request fails [UNKNOWN_PERMISSION] before Android is asked.
     */
    override fun requestPermission(name: String, callback: (Result<String>) -> Unit) {
        try {
            knownPermission(name)
        } catch (e: FlutterError) {
            return callback(Result.failure(e))
        }
        if (pendingPermission != null) return callback(Result.failure(failure(PERMISSION_DIALOG_OPEN)))
        val rationaleBefore = activity.shouldShowRequestPermissionRationale(name)
        try {
            askPermission.launch(name)
        } catch (e: RuntimeException) {
            Log.w(TAG, "host: permission dialog for $name not opened: ${e.javaClass.simpleName}")
            return callback(Result.failure(failure("Android's permission dialog could not be opened.")))
        }
        pendingPermission = callback
        pendingPermissionName = name
        pendingRationaleBefore = rationaleBefore
    }

    /** `RequestPermission`'s answer to [requestPermission]. */
    fun onPermissionAnswer(granted: Boolean) {
        val callback = pendingPermission
        val name = pendingPermissionName
        val rationaleBefore = pendingRationaleBefore
        pendingPermission = null
        pendingPermissionName = null
        if (callback == null || name == null) {
            // The process died while the dialog was up; Device access reads the state on resume.
            Log.i(TAG, "host: a permission answer with no caller, dropped")
            return
        }
        callback(Result.success(permissionAnswer(granted, rationaleBefore, activity.shouldShowRequestPermissionRationale(name))))
    }

    /** Android's settings screen for PiDroid, where a permission is turned on or off. */
    override fun openAppSettings() {
        val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", activity.packageName, null))
        try {
            activity.startActivity(intent)
        } catch (e: RuntimeException) {
            Log.w(TAG, "host: app settings not opened: ${e.javaClass.simpleName}")
            throw failure("Android's settings could not be opened.")
        }
    }

    /** Throws [UNKNOWN_PERMISSION] unless the manifest requests [name] (`PackageInfo.requestedPermissions`). */
    private fun knownPermission(name: String) {
        val info = activity.packageManager.getPackageInfo(
            activity.packageName,
            PackageManager.PackageInfoFlags.of(PackageManager.GET_PERMISSIONS.toLong()),
        )
        if (!isRequested(info.requestedPermissions, name)) throw failure(UNKNOWN_PERMISSION)
    }

    /**
     * Opens a picker with [launch], unless the one [pending] answers is already up; on false,
     * [callback] is answered. The answer comes later, through the launcher's callback.
     */
    private fun <T> open(callback: (Result<T>) -> Unit, pending: Any?, launch: () -> Unit): Boolean {
        if (pending != null) {
            callback(Result.failure(failure("The picker is already open.")))
            return false
        }
        return try {
            launch()
            true
        } catch (e: RuntimeException) {
            // E.g. ActivityNotFoundException: no app handles the picker.
            callback(Result.failure(failure("Could not open the picker: ${e.message ?: e}")))
            false
        }
    }

    /** `OpenDocumentTree`'s answer. */
    fun onTreePicked(uri: Uri?) {
        val callback = pendingTree
        pendingTree = null
        if (callback == null) {
            // The process died while the picker was up; the user can pick again.
            Log.i(TAG, "host: a folder pick with no caller, dropped")
            return
        }
        if (uri == null) return callback(Result.failure(cancelled("No folder picked.")))
        offMain(callback) {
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
        val callback = pendingExport
        pendingExport = null
        // A non-content URI is never a target (Routes.isPickedTarget refuses it anyway).
        val target = uri?.toString()?.takeIf { it.startsWith("content://") }
        synchronized(lock) { exportTarget = target }
        when {
            callback != null -> callback(Result.success(uri?.toString()))
            // The process died while the picker was up: Backup resumes with this target.
            target != null -> deliverRoute(Routes.EXPORT_PREFIX + target)
        }
    }

    /** `CreateDocument("text/markdown")`'s answer: the save target, or `null` when cancelled. */
    fun onSaveTarget(uri: Uri?) {
        val callback = pendingSave
        pendingSave = null
        if (callback == null) {
            // The process died while the picker was up: no Dart call waits for it; the user saves again.
            Log.i(TAG, "host: a save pick with no caller, dropped")
            return
        }
        // A non-content URI is never a target (Routes.isPickedTarget refuses it anyway).
        synchronized(lock) { saveTarget = uri?.toString()?.takeIf { it.startsWith("content://") } }
        callback(Result.success(uri?.toString()))
    }

    /** `OpenDocument`'s answer: stages the backup and hands over to `RestoreActivity` (this process exits). */
    fun onBackupPicked(uri: Uri?) {
        val callback = pendingRestore
        pendingRestore = null
        if (callback == null) {
            // Restoring starts only from a call the user just confirmed.
            Log.i(TAG, "host: a backup pick with no caller, dropped")
            return
        }
        if (uri == null) return callback(Result.failure(cancelled("No backup picked.")))
        offMain(callback) {
            val copy = Backup.stageRestore(app, uri)
            Restore.begin(app, copy)
            Unit
        }
    }

    /**
     * `PickMultipleVisualMedia`'s, `OpenMultipleDocuments`' or `OpenDocument`'s answer: each picked file staged
     * ([Attachments.stageAll], F2 and P0-3), answered one by one, failures included; an empty pick
     * answers an empty list. A pick with no caller (the process died meanwhile) is dropped: the
     * picker's grant ends with the activity, so the user picks again.
     */
    fun onAttachmentsPicked(uris: List<Uri>) {
        val callback = pendingAttachments
        pendingAttachments = null
        if (callback == null) {
            Log.i(TAG, "host: an attachment pick with no caller, dropped")
            return
        }
        if (uris.isEmpty()) return callback(Result.success(emptyList()))
        offMain(callback, stager) {
            Attachments.stageAll(app, uris).map {
                StagedFile(name = it.name, path = it.path, mime = it.mime, error = it.error)
            }
        }
    }

    /** Revokes the tree's grants in Rust, then unregisters it (only if Rust could revoke). */
    private fun forgetTree(name: String) {
        val out = JSONObject(Native.forgetSharedTree(name))
        failure(out)?.let { throw HostFailure(it) }
        SafTrees.forget(app, name)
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

    /**
     * Writes the staged file at [path] ([ExportFiles.staged]) over the document at [target]; on
     * any failure, a refused path included, the picked (empty or half-written) document is deleted.
     */
    private fun copy(path: String, target: Uri) {
        try {
            val src = ExportFiles.staged(app, path)
            val out = app.contentResolver.openOutputStream(target, "wt") ?: throw HostFailure("Could not open the file to save to.")
            out.use { o -> src.inputStream().use { it.copyTo(o) } }
        } catch (e: Exception) {
            Backup.discard(app, target)
            throw e
        }
    }

    private fun export(uri: Uri, pass: String, includeKeys: Boolean): String {
        // Backup.export deletes the target on any failure (the save picker's empty file too).
        val out = Backup.export(app, uri, pass, includeKeys)
        failure(out)?.let { throw HostFailure(it) }
        val n = (out.optJSONArray("databases")?.length() ?: 0) + out.optLong("files")
        return "Saved: $n files, ${Formatter.formatShortFileSize(app, out.optLong("bytes"))}"
    }

    /**
     * Runs [call] on the task queue's thread (Pigeon's `@TaskQueue`): a core failure, backup
     * failure or other exception becomes `FlutterError("host", <message>)`.
     */
    private fun <T> host(call: () -> T): T = try {
        call()
    } catch (e: FlutterError) {
        throw e
    } catch (e: HostFailure) {
        throw failure(e.message)
    } catch (e: BackupException) {
        throw failure(e.message ?: "The backup failed.")
    } catch (e: Attachments.StageException) {
        throw failure(e.message ?: "The file could not be attached.")
    } catch (e: Exception) {
        // E.g. a SecurityException from a picked URI: shown, never fatal.
        Log.w(TAG, "host: $e")
        throw failure(e.message ?: e.toString())
    }

    /** Runs the blocking [call] on [on] and answers [callback] on the main thread. */
    private fun <T> offMain(callback: (Result<T>) -> Unit, on: Executor = worker, call: () -> T) {
        on.execute {
            val result = try {
                Result.success(host(call))
            } catch (e: FlutterError) {
                Result.failure(e)
            }
            main.post { callback(result) }
        }
    }

    /** A core failure whose message is for the user. */
    private class HostFailure(override val message: String) : Exception(message)

    companion object {
        /** The save picker's suggested name. */
        const val EXPORT_NAME = "pidroid-backup.age"

        /** The one type [pickSaveTarget] saves (a conversation's Markdown export). */
        const val MARKDOWN = "text/markdown"

        /** [anytypeApprove] or [anytypeOpen] found no Anytype activity to start. */
        const val ANYTYPE_NOT_OPENED = "Anytype could not be opened."

        /** [anytypeApprove] while its screen is up. */
        const val ANYTYPE_APPROVAL_OPEN = "Anytype's approval screen is already open."

        /** [permissionGranted] or [requestPermission] for a name the manifest does not request. */
        const val UNKNOWN_PERMISSION = "Unknown permission."

        /** [requestPermission] while Android's dialog is up. */
        const val PERMISSION_DIALOG_OPEN = "Android's permission dialog is already open."

        /** Whether [requested] (`PackageInfo.requestedPermissions`, null when it requests none) names [name]. */
        fun isRequested(requested: Array<String>?, name: String): Boolean = requested?.contains(name) == true

        /**
         * [requestPermission]'s answer: `granted`; `blocked` only when Android would have shown its rationale
         * before the dialog ([rationaleBefore]: the user had denied once) and no longer does after it
         * ([rationaleAfter]): the second denial, after which Android will not ask again; else `denied`. A first
         * dialog that was dismissed has no rationale before or after, so it is `denied`, never `blocked`.
         */
        fun permissionAnswer(granted: Boolean, rationaleBefore: Boolean, rationaleAfter: Boolean): String = when {
            granted -> "granted"
            rationaleBefore && !rationaleAfter -> "blocked"
            else -> "denied"
        }

        /** Longest share subject (characters). */
        private const val MAX_SUBJECT = 200
        private const val TAG = "Pidroid"
        private const val STATE_EXPORT_TARGET = "app.pidroid.host.exportTarget"

        /** The error Dart shows ([message] is for the user). */
        private fun failure(message: String) = FlutterError("host", message, null)

        /** A picker the user backed out of. */
        private fun cancelled(message: String) = FlutterError("cancelled", message, null)

        /** The core JSON's readable failure (`message`, else `error`), or null when it succeeded. */
        fun failure(o: JSONObject): String? =
            if (o.has("error")) o.optString("message").ifEmpty { o.optString("error") } else null
    }
}
