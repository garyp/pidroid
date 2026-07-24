// tauri-plugin-file-downloader — Android implementation.
//
// Deliberately self-contained: no PiDroid-specific imports or references.
// Everything this plugin needs comes from the Android SDK, kotlinx.coroutines,
// and the Tauri Android core (`app.tauri.*`, provided by the `:tauri-android`
// Gradle project every Tauri Android app/plugin depends on).
//
// Uses android.app.DownloadManager (a system service) rather than a
// hand-rolled HTTP client: it survives process death, handles retries, and
// (per the wire-shape spec this plugin implements) writes into the app's
// external-files-dir "downloads" subdirectory — DownloadManager cannot write
// into internal app data, which is why getDownloadsRoot() below resolves to
// getExternalFilesDir(null)/downloads rather than the internal filesDir.
package app.pidroid.plugins.downloader

import android.app.Activity
import android.app.DownloadManager
import android.content.Context
import android.database.Cursor
import android.net.Uri
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

@InvokeArg
class StartDownloadArgs {
    lateinit var url: String
    lateinit var relativePath: String
    var headers: Map<String, String>? = null
    var allowMetered: Boolean? = null
    lateinit var onEvent: Channel
}

@InvokeArg
class WatchDownloadArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

@InvokeArg
class DownloadIdArgs {
    var downloadId: Long = 0
}

/**
 * Wire shape for a single `onEvent` message and for `watchDownload`'s
 * re-attached stream. Field names must stay camelCase exactly as written —
 * they are serialized as-is by Jackson (the Tauri Android core's default
 * ObjectMapper uses no naming-strategy override) and deserialized on the
 * Rust side into `DownloadEvent` (src/models.rs), which expects
 * `downloadId`/`bytesDownloaded`/`totalBytes`/`reason`/`absolutePath`.
 */
private data class DownloadEventPayload(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val reason: String? = null,
    val absolutePath: String? = null,
)

/** Same shape minus `reason` — mirrors Rust's `DownloadEntry`. */
private data class DownloadEntryPayload(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val absolutePath: String? = null,
)

@TauriPlugin
class DownloaderPlugin(private val activity: Activity) : Plugin(activity) {
    // applicationContext only — never hold the Activity itself. Downloads
    // (and their DownloadManager rows) can easily outlive the Activity that
    // started them.
    private val ctx: Context
        get() = activity.applicationContext

    private val downloadManager: DownloadManager
        get() = ctx.getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager

    private val root: File
        get() = File(ctx.getExternalFilesDir(null), "downloads")

    // SupervisorJob: one watcher coroutine throwing must not cancel its
    // siblings. Dispatchers.IO: DownloadManager.query() does a ContentProvider
    // round-trip, which is blocking I/O.
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val watchers = ConcurrentHashMap<Long, Job>()

    @Command
    fun startDownload(invoke: Invoke) {
        val args = invoke.parseArgs(StartDownloadArgs::class.java)
        val dest = File(root, args.relativePath)
        dest.parentFile?.mkdirs()

        val request = DownloadManager.Request(Uri.parse(args.url))
            .setDestinationUri(Uri.fromFile(dest))
            .setAllowedOverMetered(args.allowMetered ?: false)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE)
        args.headers?.forEach { (key, value) -> request.addRequestHeader(key, value) }

        val id = downloadManager.enqueue(request)
        startWatching(id, args.onEvent)

        // NOTE: JSObject().put(...) returns the *org.json.JSONObject*
        // supertype (JSObject doesn't override put()'s return type), which
        // Kotlin won't implicitly narrow back to JSObject — so `.put()` must
        // be a separate statement against a JSObject-typed variable, not
        // chained into the constructor call. Same pattern in
        // getDownloadsRoot() below.
        val response = JSObject()
        response.put("downloadId", id)
        invoke.resolve(response)
    }

    @Command
    fun watchDownload(invoke: Invoke) {
        val args = invoke.parseArgs(WatchDownloadArgs::class.java)
        startWatching(args.downloadId, args.onEvent)
        invoke.resolve()
    }

    @Command
    fun listDownloads(invoke: Invoke) {
        val entries = mutableListOf<DownloadEntryPayload>()
        downloadManager.query(DownloadManager.Query()).use { cursor ->
            while (cursor.moveToNext()) {
                entries.add(cursorToEntry(cursor))
            }
        }
        invoke.resolveObject(entries)
    }

    @Command
    fun cancelDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        stopWatching(args.downloadId)
        downloadManager.remove(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun removeDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        stopWatching(args.downloadId)
        downloadManager.remove(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun getDownloadsRoot(invoke: Invoke) {
        val response = JSObject()
        response.put("path", root.absolutePath)
        invoke.resolve(response)
    }

    // -------------------------------------------------------------------
    // Polling watcher
    // -------------------------------------------------------------------

    /**
     * Starts (or restarts) a coroutine that polls `DownloadManager.query()`
     * for `downloadId` and forwards each observed row to `channel` as a
     * `DownloadEventPayload`, stopping once the row reaches a terminal
     * status ("complete"/"failed") or disappears (removed/cancelled).
     *
     * Poll interval: 200ms, not the more conservative 500ms a background
     * download watcher would normally use. This plugin's downloads are
     * frequently small (test fixtures, model shards fetched in chunks) and
     * can complete well inside a 500ms window over a fast/local network —
     * too coarse a poll risks missing every in-flight "running" sample and
     * jumping straight from the initial (0-byte) sample to "complete". The
     * extra wakeups are a `ContentProvider` query, not real I/O, so the
     * tighter interval costs negligible battery for a foreground/short-lived
     * download.
     */
    private fun startWatching(downloadId: Long, channel: Channel) {
        stopWatching(downloadId)
        watchers[downloadId] = scope.launch {
            while (isActive) {
                val event = queryEvent(downloadId) ?: break
                channel.sendObject(event)
                if (event.status == "complete" || event.status == "failed") break
                delay(200)
            }
            watchers.remove(downloadId)
        }
    }

    private fun stopWatching(downloadId: Long) {
        watchers.remove(downloadId)?.cancel()
    }

    private fun queryEvent(downloadId: Long): DownloadEventPayload? {
        downloadManager.query(DownloadManager.Query().setFilterById(downloadId)).use { cursor ->
            if (!cursor.moveToFirst()) return null
            val entry = cursorToEntry(cursor)
            val reason = if (entry.status == "failed") {
                val idx = cursor.getColumnIndex(DownloadManager.COLUMN_REASON)
                if (idx >= 0) reasonToString(cursor.getInt(idx)) else null
            } else {
                null
            }
            return DownloadEventPayload(
                downloadId = entry.downloadId,
                status = entry.status,
                bytesDownloaded = entry.bytesDownloaded,
                totalBytes = entry.totalBytes,
                reason = reason,
                absolutePath = entry.absolutePath,
            )
        }
    }

    private fun cursorToEntry(cursor: Cursor): DownloadEntryPayload {
        val id = cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_ID))
        val statusCode = cursor.getInt(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS))
        val bytesDownloaded =
            cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR))
        val totalBytes = cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_TOTAL_SIZE_BYTES))
        val status = statusToString(statusCode)

        val absolutePath = if (status == "complete") {
            val idx = cursor.getColumnIndex(DownloadManager.COLUMN_LOCAL_URI)
            if (idx >= 0) cursor.getString(idx)?.let { Uri.parse(it).path } else null
        } else {
            null
        }

        return DownloadEntryPayload(
            downloadId = id,
            status = status,
            bytesDownloaded = bytesDownloaded,
            totalBytes = totalBytes,
            absolutePath = absolutePath,
        )
    }

    private fun statusToString(status: Int): String = when (status) {
        DownloadManager.STATUS_RUNNING, DownloadManager.STATUS_PENDING -> "running"
        DownloadManager.STATUS_PAUSED -> "paused"
        DownloadManager.STATUS_SUCCESSFUL -> "complete"
        DownloadManager.STATUS_FAILED -> "failed"
        else -> "failed"
    }

    private fun reasonToString(reason: Int): String = when (reason) {
        DownloadManager.ERROR_CANNOT_RESUME -> "ERROR_CANNOT_RESUME"
        DownloadManager.ERROR_DEVICE_NOT_FOUND -> "ERROR_DEVICE_NOT_FOUND"
        DownloadManager.ERROR_FILE_ALREADY_EXISTS -> "ERROR_FILE_ALREADY_EXISTS"
        DownloadManager.ERROR_FILE_ERROR -> "ERROR_FILE_ERROR"
        DownloadManager.ERROR_HTTP_DATA_ERROR -> "ERROR_HTTP_DATA_ERROR"
        DownloadManager.ERROR_INSUFFICIENT_SPACE -> "ERROR_INSUFFICIENT_SPACE"
        DownloadManager.ERROR_TOO_MANY_REDIRECTS -> "ERROR_TOO_MANY_REDIRECTS"
        DownloadManager.ERROR_UNHANDLED_HTTP_CODE -> "ERROR_UNHANDLED_HTTP_CODE"
        DownloadManager.ERROR_UNKNOWN -> "ERROR_UNKNOWN"
        DownloadManager.PAUSED_QUEUED_FOR_WIFI -> "PAUSED_QUEUED_FOR_WIFI"
        DownloadManager.PAUSED_WAITING_FOR_NETWORK -> "PAUSED_WAITING_FOR_NETWORK"
        DownloadManager.PAUSED_WAITING_TO_RETRY -> "PAUSED_WAITING_TO_RETRY"
        DownloadManager.PAUSED_UNKNOWN -> "PAUSED_UNKNOWN"
        else -> "UNKNOWN"
    }
}
