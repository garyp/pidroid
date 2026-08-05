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
//
// Redesign (docs/superpowers/specs/2026-08-05-download-plugin-network-state-redesign-design.md):
// DownloadManager's own STATUS_PENDING/STATUS_PAUSED + COLUMN_REASON do NOT
// reliably distinguish "blocked because this request disallows metered data
// and only cellular is available" from any other non-running state on
// modern (JobScheduler-backed) Android — PAUSED_QUEUED_FOR_WIFI is
// documented (AOSP DownloadManager.java Javadoc) as firing specifically when
// a download EXCEEDS A SIZE LIMIT over mobile, a distinct, legacy mechanism.
// This plugin now classifies every pending/paused row itself, combining
// DownloadManager's own genuine PAUSED_QUEUED_FOR_WIFI (size cap) and
// PAUSED_WAITING_TO_RETRY (transient backoff) reasons with a live
// ConnectivityManager check for everything else, and exposes the result as
// one of a small set of app-facing status strings (see classifyStatus's doc
// comment) — callers never see a raw DownloadManager reason for a
// pending/paused row.
package app.pidroid.plugins.downloader

import android.app.Activity
import android.app.DownloadManager
import android.content.Context
import android.content.SharedPreferences
import android.database.Cursor
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import androidx.appcompat.app.AppCompatActivity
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
import org.json.JSONObject

@InvokeArg
class StartDownloadArgs {
    lateinit var url: String
    lateinit var relativePath: String
    var headers: Map<String, String>? = null
    var allowMetered: Boolean? = null
    // Opaque caller-supplied notification text — this plugin has no concept
    // of what is being downloaded, only that a caller may want the system
    // download notification to say something more specific than the
    // destination file name (which, per TEMP_SUFFIX below, is never the
    // real final name anyway). Left null = Android's default notification
    // text (whatever DownloadManager derives on its own).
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

@InvokeArg
class ForceResumeArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

/**
 * Wire shape for a single `onEvent` message and for `watchDownload`'s
 * re-attached stream. Field names must stay camelCase exactly as written —
 * they are serialized as-is by Jackson (the Tauri Android core's default
 * ObjectMapper uses no naming-strategy override) and deserialized on the
 * Rust side into `DownloadEvent` (src/models.rs), which expects
 * `downloadId`/`bytesDownloaded`/`totalBytes`/`reason`/`absolutePath`.
 *
 * Redesign: `status` is now one of "running" | "queued" | "retrying" |
 * "blocked_metered" | "blocked_no_network" | "blocked_size_cap" |
 * "complete" | "failed" (see classifyStatus). `reason` is only ever
 * populated when `status == "failed"` — every other pause/block distinction
 * that used to be a DownloadManager reason string is now a first-class
 * status value instead.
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

/**
 * Everything the plugin needs to remember about one download in order to
 * (a) classify a pending/paused row correctly (`allowMetered`) and (b)
 * recreate the request in `forceResume` (everything else). Persisted via
 * `DownloadRequestStore` so both keep working across an app restart or
 * device reboot — the same durability `DownloadManager`'s own rows already
 * have.
 */
private data class DownloadRequestMetadata(
    val url: String,
    val relativePath: String,
    val headers: Map<String, String>?,
    val allowMetered: Boolean,
    val title: String?,
    val description: String?,
)

/**
 * Persists per-download request metadata to a private SharedPreferences
 * file, with an in-memory cache so classification (run every 200ms poll
 * tick, for every pending/paused download) never hits disk. One JSON blob
 * under a single key — the data volume (a handful of in-flight downloads at
 * most, each a few hundred bytes) makes whole-blob rewrite simpler and
 * safer than incremental JSON editing, and `SharedPreferences.Editor.apply()`
 * is async/non-blocking on the calling thread.
 *
 * Plain Android app-private storage — survives process death AND device
 * reboot, same durability `DownloadManager`'s own rows already have. Lost
 * only if the app is uninstalled or its data is cleared, matching
 * `DownloadManager`'s own rows' fate in that case too.
 *
 * `headers` can include a gated-download bearer token (e.g. the Hugging
 * Face `Authorization` header PiDroid's UI attaches for `requiresHfToken`
 * catalog entries) — this is not a NEW plaintext exposure: `DownloadManager`
 * itself already persists request headers, including this one, in its own
 * provider database for the row's entire lifetime, and this app disables
 * Auto Backup/D2D transfer (`AndroidManifest.xml`'s `allowBackup="false"`),
 * so the residual risk (root/physical extraction) is identical to the
 * pre-existing DownloadManager-side copy, not something this store adds.
 */
private class DownloadRequestStore(ctx: Context) {
    private val prefs: SharedPreferences =
        ctx.getSharedPreferences("pidroid_downloader_state", Context.MODE_PRIVATE)
    private val cache = ConcurrentHashMap<Long, DownloadRequestMetadata>()

    init {
        val raw = prefs.getString(KEY, null)
        if (raw != null) {
            try {
                val obj = JSONObject(raw)
                for (key in obj.keys()) {
                    cache[key.toLong()] = fromJson(obj.getJSONObject(key))
                }
            } catch (e: Exception) {
                // Corrupt/unreadable persisted state — start empty rather
                // than crash the plugin. DownloadManager's own rows are
                // unaffected; only our own classification/forceResume
                // metadata is lost, degrading gracefully to "assume
                // allowMetered: false" (classifyStatus's own default) and
                // forceResume rejecting until a fresh download re-seeds it.
            }
        }
    }

    fun put(downloadId: Long, metadata: DownloadRequestMetadata) {
        cache[downloadId] = metadata
        persist()
    }

    fun get(downloadId: Long): DownloadRequestMetadata? = cache[downloadId]

    fun remove(downloadId: Long) {
        if (cache.remove(downloadId) != null) persist()
    }

    /** Drops any persisted entry whose downloadId no longer has a matching
     * DownloadManager row at all — defensive cleanup for an entry that
     * somehow survived past its row's own removal (e.g. a crash between the
     * two), mirroring the app-level `findOrphanedDownloads` pattern
     * (`src/local-llm/orphan-sweep.ts`) at this plugin's own layer. Called
     * once at plugin construction. */
    fun sweepOrphans(liveDownloadIds: Set<Long>) {
        val stale = cache.keys.filter { it !in liveDownloadIds }
        if (stale.isEmpty()) return
        stale.forEach { cache.remove(it) }
        persist()
    }

    private fun persist() {
        val obj = JSONObject()
        for ((id, metadata) in cache) {
            obj.put(id.toString(), toJson(metadata))
        }
        prefs.edit().putString(KEY, obj.toString()).apply()
    }

    private fun toJson(m: DownloadRequestMetadata): JSONObject = JSONObject().apply {
        put("url", m.url)
        put("relativePath", m.relativePath)
        put("headers", m.headers?.let { headers -> JSONObject().apply { headers.forEach { (k, v) -> put(k, v) } } } ?: JSONObject.NULL)
        put("allowMetered", m.allowMetered)
        put("title", m.title ?: JSONObject.NULL)
        put("description", m.description ?: JSONObject.NULL)
    }

    private fun fromJson(obj: JSONObject): DownloadRequestMetadata {
        val headersObj = obj.optJSONObject("headers")
        val headers = headersObj?.let { h -> h.keys().asSequence().associateWith { h.getString(it) } }
        return DownloadRequestMetadata(
            url = obj.getString("url"),
            relativePath = obj.getString("relativePath"),
            headers = headers,
            allowMetered = obj.getBoolean("allowMetered"),
            title = if (obj.isNull("title")) null else obj.getString("title"),
            description = if (obj.isNull("description")) null else obj.getString("description"),
        )
    }

    companion object {
        private const val KEY = "requests"
    }
}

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
         * `cancelInternal`) and the old final file exactly as it was.
         *
         * A deliberately distinctive suffix (not `.part`/`.tmp`, which real
         * caller-supplied filenames could plausibly end in) so
         * `resolveCompletedPath`'s `removeSuffix` transform can never
         * misfire against a legitimate final filename that happens to share
         * a common temp-file extension.
         */
        private const val TEMP_SUFFIX = ".pidroid-download-tmp"
    }

    // SupervisorJob: one watcher coroutine throwing must not cancel its
    // siblings. Dispatchers.IO: DownloadManager.query() does a ContentProvider
    // round-trip, which is blocking I/O.
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val watchers = ConcurrentHashMap<Long, Job>()
    private val requestStore = DownloadRequestStore(ctx)

    init {
        // Defensive sweep: drop any persisted request metadata whose
        // downloadId no longer has a matching DownloadManager row — see
        // DownloadRequestStore.sweepOrphans's doc comment. Wrapped in
        // try/catch (whole-branch review fix): a DownloadManager query
        // failure or null Cursor here must not crash PLUGIN CONSTRUCTION
        // (during Activity create) and take every download command down
        // with it — degrade gracefully instead, same posture as
        // DownloadRequestStore's own init block just above.
        try {
            val liveIds = mutableSetOf<Long>()
            downloadManager.query(DownloadManager.Query()).use { cursor ->
                val idIdx = cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_ID)
                while (cursor.moveToNext()) liveIds.add(cursor.getLong(idIdx))
            }
            requestStore.sweepOrphans(liveIds)
        } catch (e: Exception) {
            // Best-effort cleanup only — nothing waits on this succeeding.
            // A failed sweep just means some stale metadata entries linger
            // until the next successful sweep, or their own natural
            // cleanup via cancelInternal/terminal-status removal.
        }
    }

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

        val metadata = DownloadRequestMetadata(
            url = args.url,
            relativePath = args.relativePath,
            headers = args.headers,
            allowMetered = args.allowMetered ?: false,
            title = args.title,
            description = args.description,
        )
        val id = enqueueDownload(dest, tempDest, metadata)
        requestStore.put(id, metadata)
        startWatching(id, args.onEvent)
        invoke.resolve(JSObject().put("downloadId", id))
    }

    /**
     * Redesign: replaces the paused-for-Wi-Fi cancel-then-restart the UI
     * used to orchestrate itself (PR #100). One plugin-owned action for
     * BOTH actionable states — `blocked_metered` (needs `allowMetered`
     * flipped) and `retrying` (just needs to skip DownloadManager's own
     * backoff wait) — the caller doesn't need to know or care which.
     * DownloadManager has no API to change an already-enqueued request's
     * network constraint or to force an immediate retry, so cancel-and-
     * recreate (reusing the persisted original request) is the only
     * available mechanism for either. This DOES discard any bytes already
     * downloaded — confirmed: `DownloadManager.Request.setDestinationUri`
     * rejects with `ERROR_FILE_ALREADY_EXISTS` if the destination already
     * has a file (see TEMP_SUFFIX's own doc comment on why this plugin
     * always downloads to a temp path in the first place), so a NEW request
     * can never resume an old, still-present partial file — resumability in
     * DownloadManager is scoped to a row that was never removed, not to a
     * file path. `cancelInternal` deletes the old temp file as part of
     * cancelling, so there genuinely is no partial file left to continue
     * even if there were a way to point a new request at it. PiDroid's UI
     * warns the user about this before calling `forceResume` when bytes are
     * already downloaded — this command itself has no opinion on that, it
     * just does what's asked.
     */
    @Command
    fun forceResume(invoke: Invoke) {
        val args = invoke.parseArgs(ForceResumeArgs::class.java)
        val original = requestStore.get(args.downloadId)
        if (original == null) {
            invoke.reject(
                "no persisted request metadata for downloadId ${args.downloadId} — cannot force-resume " +
                    "(app data may have been cleared, or this download predates this feature)",
            )
            return
        }

        // Re-derive the CURRENT classification rather than trusting a value
        // the caller might have cached — keeps this correct even if state
        // changed between the button rendering and the click landing.
        // Only flips allowMetered when the download was actually blocked on
        // it; for "retrying" (or any other reachable state), allowMetered is
        // carried over unchanged — a retry-backoff skip isn't a statement
        // about network permission.
        val currentStatus = queryEvent(args.downloadId)?.status
        val forceAllowMetered = currentStatus == "blocked_metered"
        val updated = original.copy(allowMetered = original.allowMetered || forceAllowMetered)

        cancelInternal(args.downloadId) // also drops args.downloadId's persisted metadata — see cancelInternal's doc comment

        val dest = File(root, updated.relativePath)
        val tempDest = File(dest.path + TEMP_SUFFIX)
        val newId = enqueueDownload(dest, tempDest, updated)
        requestStore.put(newId, updated)
        startWatching(newId, args.onEvent)
        invoke.resolve(JSObject().put("downloadId", newId))
    }

    /** Builds and enqueues a DownloadManager request for `metadata` at the
     * already-validated `dest`/`tempDest` paths, returning the new
     * downloadId. Assumes the caller has already run the containment check
     * — `startDownload` does so against fresh caller-supplied input;
     * `forceResume`'s `relativePath` is never re-validated because it's
     * always a value a PRIOR `startDownload` call already validated and
     * persisted (see `DownloadRequestMetadata`). Shared so the two commands
     * can't drift on how a request actually gets built. */
    private fun enqueueDownload(dest: File, tempDest: File, metadata: DownloadRequestMetadata): Long {
        dest.parentFile?.mkdirs()
        // A stale temp file from a previous killed/failed attempt at the
        // SAME relativePath would otherwise make setDestinationUri below
        // fail with ERROR_FILE_ALREADY_EXISTS — it's disposable scratch
        // state (never the durable final file), so clearing it is safe.
        if (tempDest.exists()) tempDest.delete()

        val request = DownloadManager.Request(Uri.parse(metadata.url))
            .setDestinationUri(Uri.fromFile(tempDest))
            .setAllowedOverMetered(metadata.allowMetered)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE)
        metadata.title?.let { request.setTitle(it) }
        metadata.description?.let { request.setDescription(it) }
        metadata.headers?.forEach { (key, value) -> request.addRequestHeader(key, value) }

        return downloadManager.enqueue(request)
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
    @Command
    fun cancelDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        cancelInternal(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun removeDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        cancelInternal(args.downloadId)
        invoke.resolve()
    }

    /** Shared body for cancelDownload/removeDownload/forceResume's internal
     * cancel-before-recreate step (renamed from the original `removeById` —
     * same body, extracted so it no longer owns `invoke.resolve()` itself,
     * since `forceResume` needs to do more work after cancelling before it
     * resolves).
     *
     * Fix round 1: `downloadManager.remove()` only ever deletes the file
     * at whatever URI IT was given as the destination — the TEMP path
     * (see TEMP_SUFFIX). For a download that already completed and got
     * atomically moved onto the final path (`resolveCompletedPath`), the
     * temp file is already gone and the row's own local_uri no longer
     * corresponds to any real file — `downloadManager.remove()` would
     * silently do nothing to the actual (final) file. Explicitly delete
     * it here so cancelling/removing reliably deletes whatever is really on
     * disk for a completed row.
     *
     * Fix round 2 (CONFIRMED data-loss finding): the derived FINAL path
     * must ONLY be deleted when the row's status is STATUS_SUCCESSFUL
     * (i.e. the atomic move has already happened, so the final path
     * really is this row's own file). For a running/paused/failed row,
     * `local_uri` still ends in TEMP_SUFFIX but the atomic move has NOT
     * happened yet — the final path (if one exists) belongs to a
     * DIFFERENT, PREVIOUS download that is still the entry's valid,
     * in-use file (exactly the redownloadEntry scenario: old model
     * ready, new temp download in flight). Deleting the derived final
     * path unconditionally here (the round-1 bug) meant cancelling an
     * in-flight re-download deleted the still-valid OLD model too — a
     * plain Cancel must never touch a file this row never produced.
     *
     * Fix round 3 (residual data-loss finding): `STATUS_SUCCESSFUL`
     * alone is NOT proof the move already happened — the temp→final
     * rename is LAZY, only ever performed inside `resolveCompletedPath`
     * (called from `cursorToEntry`, itself only reached via the polling
     * watcher's next 200ms tick or a `listDownloads()` call). DownloadManager
     * can flip a row to `STATUS_SUCCESSFUL` before that next tick ever
     * runs — and `stopWatching()` above can cancel the watcher coroutine
     * mid-`delay(200)` before it ever observes this row as complete,
     * narrowing but not closing the window. In that window this row's temp
     * file is STILL the fully-downloaded new content (not yet moved) and
     * the string-derived final path is STILL the previous download's file
     * — deleting it would be the exact same data loss as the round-2 bug,
     * just gated on a status flip instead of a `TEMP_SUFFIX` check. The
     * only reliable signal that the move actually ran is the temp file's
     * own absence (mirrors `resolveCompletedPath`'s own race-safety logic):
     * only delete the derived final path when the row is
     * `STATUS_SUCCESSFUL` AND its temp file no longer exists.
     *
     * Redesign: also drops this downloadId's persisted request metadata —
     * a cancelled/removed row never needs force-resuming again. */
    private fun cancelInternal(downloadId: Long) {
        stopWatching(downloadId)
        downloadManager.query(DownloadManager.Query().setFilterById(downloadId)).use { cursor ->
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
        downloadManager.remove(downloadId)
        requestStore.remove(downloadId)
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
     *
     * Redesign: also drops this downloadId's persisted request metadata
     * once a terminal status is observed — a completed or genuinely-failed
     * download never needs `forceResume` again.
     */
    private fun startWatching(downloadId: Long, channel: Channel) {
        stopWatching(downloadId)
        watchers[downloadId] = scope.launch {
            while (isActive) {
                val event = queryEvent(downloadId) ?: break
                channel.sendObject(event)
                if (event.status == "complete" || event.status == "failed") {
                    requestStore.remove(downloadId)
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

    /** Redesign: `reason` is now only populated for a genuinely `"failed"`
     * row — every pause/block distinction that used to be conveyed via a
     * DownloadManager reason string on a "paused" event is now a
     * first-class value of `status` itself (see `classifyStatus`), computed
     * by `cursorToEntry` and passed through unchanged here. */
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

    /** Redesign: status is now `classifyStatus`'s result, not the old
     * 4-value `statusToString` — shared by BOTH `listDownloads()` (via this
     * function) and the polling watcher (via `queryEvent`, which also calls
     * this function), so a boot-time `listDownloads()` row is classified
     * exactly as precisely as a live polled event. Closes a gap the
     * original PR #100 review flagged (finding #7): `DownloadEntry` never
     * carried a reason before, so a reattached download had to wait for the
     * first poll tick to show the right UI — now `DownloadEntry` and
     * `DownloadEvent` are symmetric, both always carrying the fully
     * classified status. */
    private fun cursorToEntry(cursor: Cursor): DownloadEntryPayload {
        val id = cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_ID))
        val statusCode = cursor.getInt(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS))
        val bytesDownloaded =
            cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR))
        val totalBytes = cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_TOTAL_SIZE_BYTES))
        val status = classifyStatus(id, statusCode, cursor)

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

    /**
     * Resolves DownloadManager's own coarse status/reason into the
     * app-facing status enum: "running" | "queued" | "retrying" |
     * "blocked_metered" | "blocked_no_network" | "blocked_size_cap" |
     * "complete" | "failed". See
     * docs/superpowers/specs/2026-08-05-download-plugin-network-state-redesign-design.md
     * §1-2 for the full rationale.
     *
     * `PAUSED_QUEUED_FOR_WIFI`/`PAUSED_WAITING_TO_RETRY` are checked FIRST
     * because they're DownloadManager's own authoritative signal for a
     * specific, real, documented mechanism (a size-over-mobile cap, and a
     * transient-error backoff respectively) — no need or ability to
     * second-guess those with our own network check. The network-derived
     * branches only apply to the remaining, otherwise-unexplained
     * pending/paused cases — exactly the gap the original PR #100 got
     * wrong (treating PAUSED_QUEUED_FOR_WIFI as if it covered the general
     * "this request disallows metered" case too, which it never did).
     */
    private fun classifyStatus(downloadId: Long, statusCode: Int, cursor: Cursor): String = when (statusCode) {
        DownloadManager.STATUS_RUNNING -> "running"
        DownloadManager.STATUS_SUCCESSFUL -> "complete"
        DownloadManager.STATUS_FAILED -> "failed"
        DownloadManager.STATUS_PENDING, DownloadManager.STATUS_PAUSED -> {
            val nativeReason = if (statusCode == DownloadManager.STATUS_PAUSED) {
                val idx = cursor.getColumnIndex(DownloadManager.COLUMN_REASON)
                if (idx >= 0) cursor.getInt(idx) else null
            } else {
                null
            }
            when {
                nativeReason == DownloadManager.PAUSED_QUEUED_FOR_WIFI -> "blocked_size_cap"
                nativeReason == DownloadManager.PAUSED_WAITING_TO_RETRY -> "retrying"
                else -> {
                    // requestStore default false: matches startDownload's
                    // own real default (args.allowMetered ?: false) — the
                    // safe assumption when persisted metadata is somehow
                    // missing, rather than silently hiding a real block.
                    val requestAllowsMetered = requestStore.get(downloadId)?.allowMetered ?: false
                    when (currentMeteredAvailability()) {
                        MeteredAvailability.NO_NETWORK -> "blocked_no_network"
                        MeteredAvailability.METERED_ONLY -> if (requestAllowsMetered) "queued" else "blocked_metered"
                        MeteredAvailability.UNMETERED_AVAILABLE -> "queued"
                    }
                }
            }
        }
        else -> "failed"
    }

    private enum class MeteredAvailability { UNMETERED_AVAILABLE, METERED_ONLY, NO_NETWORK }

    /** A plain synchronous read inside the existing 200ms poll loop (called
     * from `classifyStatus`, itself called from `cursorToEntry`) — not a
     * registered `NetworkCallback`. The poll loop already exists at this
     * cadence for DownloadManager itself; a callback would add a second
     * lifecycle to manage (register/unregister, thread-safety between the
     * callback and the polling coroutine) for a case where at most one or
     * two downloads are ever being watched at once. */
    private fun currentMeteredAvailability(): MeteredAvailability {
        val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val network = cm.activeNetwork ?: return MeteredAvailability.NO_NETWORK
        val caps = cm.getNetworkCapabilities(network) ?: return MeteredAvailability.NO_NETWORK
        if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
            return MeteredAvailability.NO_NETWORK
        }
        return if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) {
            MeteredAvailability.UNMETERED_AVAILABLE
        } else {
            MeteredAvailability.METERED_ONLY
        }
    }

    /** Redesign: only ever called for a genuinely `"failed"` row now (see
     * `queryEvent`) — trimmed to the ERROR_* mappings only. The PAUSED_*
     * constants this used to also map are now read as raw ints directly in
     * `classifyStatus`, compared against `DownloadManager.PAUSED_QUEUED_FOR_WIFI`/
     * `PAUSED_WAITING_TO_RETRY`, and turned into one of the new app-facing
     * status values instead of a passthrough reason string. */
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
        else -> "UNKNOWN"
    }
}
