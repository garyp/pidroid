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
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.database.Cursor
import android.net.Uri
import android.util.Log
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.NotificationCompat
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
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

@InvokeArg
class StartDownloadArgs {
    lateinit var url: String
    lateinit var relativePath: String
    var headers: Map<String, String>? = null
    var allowMetered: Boolean? = null
    // Opaque caller-supplied notification text — this plugin has no concept
    // of what is being downloaded, only that a caller may want the
    // notification to say something more specific than the destination file
    // name (which, per TEMP_SUFFIX below, is never the real final name
    // anyway). `title` doubles as this plugin's OWN notification's title
    // (see postProgressNotification) — DownloadManager's own notification is
    // suppressed (VISIBILITY_HIDDEN) and never shown, so this text is never
    // "Android's default notification text" in practice; null just falls
    // back to a generic "Downloading" label.
    var title: String? = null
    var description: String? = null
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

    private val notificationManager: NotificationManager
        get() = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager

    private val root: File
        get() = File(ctx.getExternalFilesDir(null), "downloads")

    // downloadId -> caller-supplied title (StartDownloadArgs.title), used as
    // this plugin's own notification's title. Populated only in
    // startDownload (watchDownload re-attaches to an existing row with no
    // title of its own — the notification then falls back to a generic
    // label). Cleaned up in removeById and once a row reaches a terminal
    // status, so this can't grow unbounded across a long session.
    private val notificationTitles = ConcurrentHashMap<Long, String>()
    @Volatile
    private var notificationChannelCreated = false

    companion object {
        /**
         * Fix round 1 (Task 7 review, per-SoC model selection): EVERY
         * download now targets a temp destination (`finalPath + TEMP_SUFFIX`)
         * and gets atomically moved (`File.renameTo`, an atomic same-
         * filesystem rename) onto the FINAL destination only once
         * DownloadManager reports it complete — see `resolveCompletedPath`.
         *
         * Why: `DownloadManager.Request.setDestinationUri` rejects with
         * `ERROR_FILE_ALREADY_EXISTS` if given a path that already has a
         * file, so re-downloading a variant to the SAME fixed
         * `modelRelativePath(entry)` (the whole point of the on-disk-path
         * normalization in Task 6) used to require deleting the OLD working
         * file BEFORE the new download even started — violating the plan's
         * fail-closed constraint (a failed re-download left NO file at all).
         * Downloading to a temp path sidesteps the constraint entirely: the
         * OLD file at the final path is untouched (and still fully usable)
         * for the ENTIRE duration of the new download, and is only ever
         * replaced by a single atomic rename once the new content is fully
         * on disk and DownloadManager has confirmed success. A failed/
         * cancelled re-download leaves the temp file orphaned (cleaned up by
         * `removeById`) and the old final file exactly as it was.
         *
         * A deliberately distinctive suffix (not `.part`/`.tmp`, which real
         * caller-supplied filenames could plausibly end in) so
         * `resolveCompletedPath`'s `removeSuffix` transform can never
         * misfire against a legitimate final filename that happens to share
         * a common temp-file extension.
         */
        private const val TEMP_SUFFIX = ".pidroid-download-tmp"

        /** Notification channel for this plugin's own download-progress notification. */
        private const val NOTIFICATION_CHANNEL_ID = "pidroid_downloads"

        private const val TAG = "PiDroidFileDownloader"
    }

    // SupervisorJob: one watcher coroutine throwing must not cancel its
    // siblings. Dispatchers.IO: DownloadManager.query() does a ContentProvider
    // round-trip, which is blocking I/O.
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val watchers = ConcurrentHashMap<Long, Job>()

    @Command
    fun startDownload(invoke: Invoke) {
        val args = invoke.parseArgs(StartDownloadArgs::class.java)

        // Containment check. The Rust command (`start_download` in
        // src/lib.rs) already rejects absolute paths and `..` components
        // before dispatching here, and that is the check every PiDroid caller
        // actually passes through. This one is deliberate duplication: this
        // plugin module is documented as standalone-extractable (see the file
        // header — no PiDroid-specific imports), so it must not depend on a
        // caller-side check for the containment of a path it turns into a
        // DownloadManager destination. Canonical-prefix rather than a string
        // test on the raw input: canonicalPath resolves `..`, `.` AND
        // symlinks, and it works on a path that does not exist yet. It can
        // throw IOException, which fails CLOSED: PluginManager.kt wraps every
        // command dispatch in `catch (e: Exception) -> invoke.reject(...)`, so
        // an unresolvable path rejects the download rather than proceeding.
        val dest = File(root, args.relativePath)
        val rootCanonical = root.canonicalPath
        val destCanonical = dest.canonicalPath
        if (destCanonical != rootCanonical &&
            !destCanonical.startsWith(rootCanonical + File.separator)
        ) {
            invoke.reject("invalid relativePath: resolves outside the downloads root")
            return
        }

        // Fix round 1: DownloadManager targets the TEMP destination, never
        // the final one directly — see TEMP_SUFFIX's doc comment. The temp
        // path is derived from the already-validated final path (same
        // parent directory, suffix appended to the filename), so it is
        // within the root by construction; the canonical check above still
        // covers it transitively, but re-derive+re-check explicitly anyway
        // since this plugin is documented as standalone-extractable and
        // must not rely on that transitivity being obvious to a future
        // reader.
        val tempDest = File(dest.path + TEMP_SUFFIX)
        val tempDestCanonical = tempDest.canonicalPath
        if (tempDestCanonical != rootCanonical &&
            !tempDestCanonical.startsWith(rootCanonical + File.separator)
        ) {
            invoke.reject("invalid relativePath: temp destination resolves outside the downloads root")
            return
        }

        dest.parentFile?.mkdirs()
        // A stale temp file from a previous killed/failed attempt at the
        // SAME relativePath would otherwise make setDestinationUri below
        // fail with ERROR_FILE_ALREADY_EXISTS — it's disposable scratch
        // state (never the durable final file), so clearing it is safe.
        if (tempDest.exists()) tempDest.delete()

        // VISIBILITY_HIDDEN, not VISIBLE: DownloadManager's own auto-generated
        // notification has no public API to customize its tap action, and
        // tapping it while a download is in progress is a well-known dead end
        // on modern Android — see postProgressNotification's doc comment.
        // This plugin posts its own notification instead (below), so
        // DownloadManager's is suppressed entirely rather than showing two.
        // Requires android.permission.DOWNLOAD_WITHOUT_NOTIFICATION, declared
        // in this plugin's own AndroidManifest.xml.
        val request = DownloadManager.Request(Uri.parse(args.url))
            .setDestinationUri(Uri.fromFile(tempDest))
            .setAllowedOverMetered(args.allowMetered ?: false)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_HIDDEN)
        args.title?.let { request.setTitle(it) }
        args.description?.let { request.setDescription(it) }
        args.headers?.forEach { (key, value) -> request.addRequestHeader(key, value) }

        val id = downloadManager.enqueue(request)
        args.title?.let { notificationTitles[id] = it }
        startWatching(id, args.onEvent)
        invoke.resolve(JSObject().put("downloadId", id))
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

    // cancelDownload and removeDownload are intentionally the same operation.
    // DownloadManager has no separate "abort but keep the row" call:
    // `DownloadManager.remove(id)` both stops an in-flight download AND
    // deletes its row plus any partial file, so it is the correct
    // implementation of each. Two commands rather than one because the two
    // wire-level intents differ for the CALLER (stop this running download vs.
    // forget this finished one), and the guest-js/Rust surface is a
    // 1:1 mirror of that; keeping both names means neither caller has to know
    // they collapse to one Android primitive.
    // Block bodies, not `= removeById(invoke)`: Tauri's PluginManager
    // discovers commands reflectively by name/signature, so an unambiguous
    // `void (Invoke)` shape is worth the two extra lines.
    @Command
    fun cancelDownload(invoke: Invoke) {
        removeById(invoke)
    }

    @Command
    fun removeDownload(invoke: Invoke) {
        removeById(invoke)
    }

    private fun removeById(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        stopWatching(args.downloadId)
        try {
            cancelNotification(args.downloadId)
        } catch (t: Throwable) {
            Log.w(TAG, "[pidroid:downloads] failed to cancel notification for id=${args.downloadId}", t)
        }
        notificationTitles.remove(args.downloadId)
        // Fix round 1: `downloadManager.remove()` only ever deletes the file
        // at whatever URI IT was given as the destination — the TEMP path
        // (see TEMP_SUFFIX). For a download that already completed and got
        // atomically moved onto the final path (`resolveCompletedPath`), the
        // temp file is already gone and the row's own local_uri no longer
        // corresponds to any real file — `downloadManager.remove()` would
        // silently do nothing to the actual (final) file. Explicitly delete
        // it here so `removeDownload` reliably deletes whatever is really on
        // disk for a completed row.
        //
        // Fix round 2 (CONFIRMED data-loss finding): the derived FINAL path
        // must ONLY be deleted when the row's status is STATUS_SUCCESSFUL
        // (i.e. the atomic move has already happened, so the final path
        // really is this row's own file). For a running/paused/failed row,
        // `local_uri` still ends in TEMP_SUFFIX but the atomic move has NOT
        // happened yet — the final path (if one exists) belongs to a
        // DIFFERENT, PREVIOUS download that is still the entry's valid,
        // in-use file (exactly the redownloadEntry scenario: old model
        // ready, new temp download in flight). Deleting the derived final
        // path unconditionally here (the round-1 bug) meant cancelling an
        // in-flight re-download deleted the still-valid OLD model too — a
        // plain Cancel must never touch a file this row never produced.
        //
        // Fix round 3 (residual data-loss finding): `STATUS_SUCCESSFUL`
        // alone is NOT proof the move already happened — the temp→final
        // rename is LAZY, only ever performed inside `resolveCompletedPath`
        // (called from `cursorToEntry`, itself only reached via the polling
        // watcher's next 200ms tick or a `listDownloads()` call). DownloadManager
        // can flip a row to `STATUS_SUCCESSFUL` before that next tick ever
        // runs — and `stopWatching(args.downloadId)` above can cancel the
        // watcher coroutine mid-`delay(200)` before it ever observes this
        // row as complete, narrowing but not closing the window. In that
        // window this row's temp file is STILL the fully-downloaded new
        // content (not yet moved) and the string-derived final path is
        // STILL the previous download's file — deleting it would be the
        // exact same data loss as the round-2 bug, just gated on a status
        // flip instead of a `TEMP_SUFFIX` check. The only reliable signal
        // that the move actually ran is the temp file's own absence
        // (mirrors `resolveCompletedPath`'s own race-safety logic): only
        // delete the derived final path when the row is
        // `STATUS_SUCCESSFUL` AND its temp file no longer exists.
        downloadManager.query(DownloadManager.Query().setFilterById(args.downloadId)).use { cursor ->
            if (cursor.moveToFirst()) {
                val statusCode = cursor.getInt(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS))
                val idx = cursor.getColumnIndex(DownloadManager.COLUMN_LOCAL_URI)
                val localUriPath = if (idx >= 0) cursor.getString(idx)?.let { Uri.parse(it).path } else null
                if (localUriPath != null) {
                    val tempFile = File(localUriPath)
                    val tempExisted = tempFile.exists()
                    tempFile.delete()
                    if (statusCode == DownloadManager.STATUS_SUCCESSFUL &&
                        localUriPath.endsWith(TEMP_SUFFIX) &&
                        !tempExisted
                    ) {
                        File(localUriPath.removeSuffix(TEMP_SUFFIX)).delete()
                    }
                }
            }
        }
        downloadManager.remove(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun getDownloadsRoot(invoke: Invoke) {
        invoke.resolve(JSObject().put("path", root.absolutePath))
    }

    /**
     * Tauri's Android core calls this on the outgoing `Plugin` instance when
     * the hosting `Activity` is destroyed (e.g. a configuration change like
     * rotation recreates the `Activity`, which recreates every `@TauriPlugin`
     * with it — see `Plugin.kt`'s `triggerOnDestroy`, which calls this
     * overload before the deprecated no-arg one). Without this override,
     * `scope` (backed by a `SupervisorJob`, so cancelling one watcher can't
     * cancel it) is never cancelled: every in-flight 200ms poll loop keeps
     * running forever on the orphaned plugin instance, leaking a coroutine
     * per active download until process death.
     */
    override fun onDestroy(activity: AppCompatActivity) {
        scope.cancel()
        watchers.clear()
        notificationTitles.clear()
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
                // Never let a notification-posting failure (e.g. an OEM
                // quirk in NotificationManager) take down progress tracking
                // itself — the onEvent channel above is the load-bearing
                // contract callers depend on; the notification is UX sugar.
                try {
                    postProgressNotification(downloadId, event)
                } catch (t: Throwable) {
                    Log.w(TAG, "[pidroid:downloads] failed to post notification for id=$downloadId", t)
                }
                if (event.status == "complete" || event.status == "failed") {
                    notificationTitles.remove(downloadId)
                    break
                }
                delay(200)
            }
            watchers.remove(downloadId)
        }
    }

    private fun stopWatching(downloadId: Long) {
        watchers.remove(downloadId)?.cancel()
    }

    // -------------------------------------------------------------------
    // This plugin's own download-progress notification
    // -------------------------------------------------------------------
    //
    // DownloadManager.Request has no public API to set a custom tap action
    // (PendingIntent/content-intent) on the notification it generates for
    // VISIBILITY_VISIBLE. On modern Android, tapping that notification WHILE
    // a download is running is handled entirely by the OS: it targets a
    // system "downloads list" Activity that is not guaranteed to exist or be
    // reachable for a third-party app's rows, so on many devices/Android
    // versions tapping it does nothing at all — the exact bug this
    // replaces. Since there is no way to customize the OS notification's
    // behavior, startDownload sets VISIBILITY_HIDDEN and this plugin posts
    // its own notification instead, with a tap action this app fully
    // controls: bring PiDroid to the foreground.

    // downloadId.toInt() is used below as both the notification ID and the
    // PendingIntent request code. DownloadManager row IDs are SQLite
    // `_id`-style auto-increment Longs that start at 1 — truncation only
    // matters north of Int.MAX_VALUE (~2.1 billion downloads in one
    // installation's lifetime), so this is a deliberate, safe narrowing, not
    // an overflow risk in practice.

    private fun ensureNotificationChannel() {
        if (notificationChannelCreated) return
        val channel = NotificationChannel(
            NOTIFICATION_CHANNEL_ID,
            "Downloads",
            NotificationManager.IMPORTANCE_LOW, // LOW = no sound, still shows in status bar
        ).apply {
            description = "Shows progress for file downloads"
            setShowBadge(false)
        }
        notificationManager.createNotificationChannel(channel)
        notificationChannelCreated = true
    }

    /**
     * Tap action for a download notification: bring the app to the
     * foreground. Built via `getLaunchIntentForPackage` (not a reference to
     * `MainActivity`) so this plugin stays standalone-extractable — see the
     * file header.
     */
    private fun tapPendingIntent(downloadId: Long): PendingIntent {
        val launchIntent = ctx.packageManager.getLaunchIntentForPackage(ctx.packageName)
            ?: Intent(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_LAUNCHER)
                .setPackage(ctx.packageName)
        launchIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        return PendingIntent.getActivity(
            ctx,
            downloadId.toInt(),
            launchIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun postProgressNotification(downloadId: Long, event: DownloadEventPayload) {
        ensureNotificationChannel()
        val title = notificationTitles[downloadId] ?: "Downloading"
        val builder = NotificationCompat.Builder(ctx, NOTIFICATION_CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle(title)
            .setContentIntent(tapPendingIntent(downloadId))
            .setOnlyAlertOnce(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
        when (event.status) {
            "running" -> {
                builder.setOngoing(true)
                builder.setContentText("Downloading…")
                // Progress bar scale is permille (0..1000), not raw byte
                // counts: model downloads in this app can be multi-gigabyte,
                // and NotificationCompat.setProgress's (max, progress) are
                // both plain Ints — a raw byte count over ~2 GB overflows
                // Int.MAX_VALUE and wraps, corrupting the bar. Scaling to a
                // fixed small range sidesteps the file-size ceiling entirely.
                if (event.totalBytes > 0) {
                    val permille = ((event.bytesDownloaded * 1000) / event.totalBytes)
                        .toInt().coerceIn(0, 1000)
                    builder.setProgress(1000, permille, false)
                } else {
                    builder.setProgress(0, 0, true)
                }
            }
            "paused" -> {
                builder.setOngoing(true)
                builder.setContentText("Paused")
            }
            "complete" -> {
                builder.setOngoing(false)
                builder.setAutoCancel(true)
                builder.setContentText("Download complete")
            }
            "failed" -> {
                builder.setOngoing(false)
                builder.setAutoCancel(true)
                builder.setContentText("Download failed")
            }
        }
        notificationManager.notify(downloadId.toInt(), builder.build())
        // Test-observable marker (mirrors AgentService's [pidroid:5e] pattern) —
        // tests/android/file-downloader.spec.ts asserts on this to confirm
        // this plugin's OWN notification (tappable, opens the app) was posted,
        // as opposed to DownloadManager's own (VISIBILITY_HIDDEN, suppressed).
        Log.d(TAG, "[pidroid:downloads] notification posted: id=$downloadId status=${event.status} title=$title")
    }

    private fun cancelNotification(downloadId: Long) {
        notificationManager.cancel(downloadId.toInt())
        Log.d(TAG, "[pidroid:downloads] notification cancelled: id=$downloadId")
    }

    private fun queryEvent(downloadId: Long): DownloadEventPayload? {
        downloadManager.query(DownloadManager.Query().setFilterById(downloadId)).use { cursor ->
            if (!cursor.moveToFirst()) return null
            val entry = cursorToEntry(cursor)
            // COLUMN_REASON is populated by DownloadManager for both terminal
            // failures (ERROR_*) and non-terminal pauses (PAUSED_*, e.g.
            // "waiting for wifi") — reasonToString() maps both families, so
            // both statuses need to read the column.
            val reason = if (entry.status == "failed" || entry.status == "paused") {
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
            val localUriPath = if (idx >= 0) cursor.getString(idx)?.let { Uri.parse(it).path } else null
            resolveCompletedPath(localUriPath)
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

    /**
     * For a "complete" row, `localUriPath` is whatever `setDestinationUri`
     * was given — always our TEMP path (see TEMP_SUFFIX), never the final
     * one. This performs the one-time atomic replace of the final
     * destination with the completed temp file and returns the FINAL
     * absolute path — never the temp one — so every caller (the `onEvent`
     * "complete" message via `queryEvent`, and every `listDownloads()` row,
     * including a row observed complete for the first time after a process
     * restart, when no watcher was running to catch it earlier) sees the
     * real, permanent file location.
     *
     * Idempotent AND safe under concurrent callers (`listDownloads()` racing
     * the polling watcher — both funnel through `cursorToEntry`, so the same
     * row can be resolved from two threads at nearly the same instant): if
     * the move already happened (temp file gone, final file present), this
     * just returns the final path without touching the filesystem again.
     * See the fix round 2 note on the retry fallback below for how a
     * genuine race between two callers is told apart from a real rename
     * failure — this is NOT "call it any number of times, from any number
     * of threads, with no further care", the two branches below matter.
     *
     * `File.renameTo` is used because it maps to POSIX `rename(2)` on the
     * same filesystem, which atomically REPLACES an existing destination —
     * exactly the semantics a re-download onto an already-populated fixed
     * path (Task 6/7's variant re-download) needs: the OLD final file stays
     * fully intact and usable for the entire download, and is swapped for
     * the new one in a single filesystem operation only once the new
     * content is completely on disk. `renameTo` can occasionally fail on
     * some filesystem/OS combinations even for a same-directory rename; the
     * fallback below trades strict atomicity for NOT leaving a
     * fully-downloaded model stuck at a temp path forever — failure of both
     * attempts returns null rather than ever reporting the temp path as if
     * it were the real file.
     *
     * Fix round 2 (PLAUSIBLE finding): `renameTo` returning `false` is
     * ambiguous — it means either "the destination refused the rename" OR
     * "the SOURCE (temp file) no longer exists", and a concurrent caller
     * winning the race is exactly the second case. The original fallback
     * conflated the two: thread A renames temp→final successfully; thread
     * B (already past its own `tempFile.exists()` check before A's rename
     * ran) then calls `renameTo`, which fails because the source is gone —
     * NOT because the destination refused it — but the old code read that
     * as "destination refused, clear it and retry", deleting the final
     * file A had JUST correctly produced. The retry then fails too (temp
     * really is gone), so the download would incorrectly resolve to "no
     * final file" even though A's result was completely correct.
     * Re-checking `tempFile.exists()` before the destructive delete
     * distinguishes the two cases: if the temp file is ALREADY gone by the
     * time we'd retry, some other caller (almost certainly this exact race)
     * already completed the move — trust the existing final file and
     * return it rather than destroying it.
     */
    private fun resolveCompletedPath(localUriPath: String?): String? {
        if (localUriPath == null) return null
        if (!localUriPath.endsWith(TEMP_SUFFIX)) {
            // Not one of ours (shouldn't happen — every startDownload above
            // always targets a temp path) — return as-is defensively rather
            // than mangling an unrecognized path.
            return localUriPath
        }
        val finalPath = localUriPath.removeSuffix(TEMP_SUFFIX)
        val tempFile = File(localUriPath)
        val finalFile = File(finalPath)
        if (tempFile.exists()) {
            var moved = tempFile.renameTo(finalFile)
            if (!moved && finalFile.exists()) {
                if (!tempFile.exists()) {
                    // The source disappeared between our first check and
                    // this renameTo attempt — another caller (a concurrent
                    // listDownloads()/queryEvent() resolving the SAME row)
                    // already won the race and moved it. The final file is
                    // its correct, just-produced result: trust it, do NOT
                    // delete it.
                    return finalPath
                }
                // Genuine same-directory renameTo refusal on some
                // filesystem/OS combination (temp file still there, so this
                // isn't the race above) — clear the destination and retry
                // once.
                finalFile.delete()
                moved = tempFile.renameTo(finalFile)
            }
            if (!moved) return null
        }
        return if (finalFile.exists()) finalPath else null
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
