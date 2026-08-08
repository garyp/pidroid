package app.pidroid.plugins.downloader

import android.content.Context
import android.content.SharedPreferences
import java.util.concurrent.ConcurrentHashMap
import org.json.JSONObject

/**
 * Everything the engine needs to remember about one download in order to
 * (a) classify it correctly (`allowMetered`), (b) recreate the request for
 * `forceRestart` (everything else), and (c) resume it for `forceResume`
 * (`bytesDownloaded` + `validator`, added for the UIDT engine — see the
 * design spec's Transfer Engine section). Persisted via
 * `DownloadRequestStore` so all of this keeps working across an app
 * restart, device reboot, or the `:downloader` process being force-stopped
 * independently of the main process.
 */
data class DownloadRequestMetadata(
    val url: String,
    val relativePath: String,
    val headers: Map<String, String>?,
    val allowMetered: Boolean,
    val title: String?,
    val description: String?,
    /** Bytes of the temp file already on disk for this download, as of
     * the last throttled persist (see DownloadEngine's progress-persist
     * throttle) — NOT necessarily exactly what's on disk right this
     * instant. A process kill loses at most a few seconds/MB of resume
     * precision, never correctness: `forceResume` just re-requests from a
     * slightly earlier offset than the true one, and the server's
     * response (206 vs 200) is still the authority on whether that offset
     * is valid at all. */
    val bytesDownloaded: Long = 0,
    /** The `ETag` or `Last-Modified` value from the response that produced
     * the bytes already on disk, used as `If-Range` on the next resume
     * attempt. Null if the server sent neither (resume is still attempted
     * without a validator — see RangeResume.kt's `buildResumeHeaders`). */
    val validator: String? = null,
    /** True iff the user explicitly paused this download (`DownloadEngine
     * .pauseDownload`) and it has not since been explicitly resumed
     * (`unpauseDownload`). Distinct from the network-driven
     * `blocked_metered`/`blocked_no_network` classifications: those
     * auto-resume the moment conditions change, this one does not —
     * `rescheduleLiveDownloads()`'s boot-time sweep skips any download with
     * `paused == true`, so it stays paused across app/device restarts until
     * the user (or a future notification action) explicitly resumes it. */
    val paused: Boolean = false,
)

/**
 * Persists per-download request metadata to a private SharedPreferences
 * file, with an in-memory cache. One JSON blob under a single key.
 *
 * Owned by the `:downloader` process (relocated from the main process in
 * this task) — see the design spec's rationale: cross-process
 * SharedPreferences access has real hazards on modern Android
 * (MODE_MULTI_PROCESS has been unreliable/deprecated since N), so a
 * single-owner-process model is safer than shared access. The main
 * process never touches this file directly; it only ever sees this data
 * via the Messenger IPC (DownloadIpcProtocol).
 *
 * Plain Android app-private storage — survives process death AND device
 * reboot. Lost only if the app is uninstalled or its data is cleared.
 *
 * `headers` can include a gated-download bearer token (e.g. the Hugging
 * Face `Authorization` header PiDroid's UI attaches for `requiresHfToken`
 * catalog entries), so this file is the ONLY at-rest copy of that token
 * outside Stronghold. (The pre-UIDT version of this comment justified the
 * exposure by pointing at DownloadManager, which persisted the same headers
 * in its own provider database for the row's whole lifetime — that
 * component is gone, so there is no longer a second copy to compare
 * against.) The absolute risk is unchanged by the migration: app-private
 * storage, with Auto Backup / D2D transfer disabled app-wide
 * (`AndroidManifest.xml`'s `allowBackup="false"`), leaves root/physical
 * extraction as the residual exposure. Entries are removed on completion
 * (`DownloadEngine.handleResponseInner`) and on cancel/remove, so the token
 * is not retained beyond the download that needs it.
 */
class DownloadRequestStore(ctx: Context) {
    private val prefs: SharedPreferences =
        ctx.getSharedPreferences("pidroid_downloader_state", Context.MODE_PRIVATE)
    private val cache = ConcurrentHashMap<Long, DownloadRequestMetadata>()

    // Serialises every read-modify-write mutation below (and its persist()).
    // ConcurrentHashMap makes a single get/put atomic, but the "read current,
    // copy with one field changed, put it back" sequence in updateProgress/
    // updatePaused/updateAllowMetered is NOT atomic across methods: two of them
    // racing on the same id (e.g. an aborting attempt's final updateProgress
    // interleaving with a user's updatePaused) can lose one field's write —
    // observed as a paused download coming back "running" after a relaunch
    // because the paused flag was clobbered before it was persisted. The
    // targeted-field-update design comments below reduce, but do not eliminate,
    // that window on their own; this lock closes it.
    private val writeLock = Any()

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
                // than crash the engine.
            }
        }
    }

    fun put(downloadId: Long, metadata: DownloadRequestMetadata) = synchronized(writeLock) {
        cache[downloadId] = metadata
        persist()
    }

    fun get(downloadId: Long): DownloadRequestMetadata? = cache[downloadId]

    fun remove(downloadId: Long) = synchronized(writeLock) {
        if (cache.remove(downloadId) != null) persist()
    }

    /** Updates only the resume-state fields for an in-progress download,
     * called on DownloadEngine's throttled persist cadence (not on every
     * chunk — see the design spec's progress-persistence rationale). */
    fun updateProgress(downloadId: Long, bytesDownloaded: Long, validator: String?) = synchronized(writeLock) {
        val current = cache[downloadId] ?: return@synchronized
        cache[downloadId] = current.copy(bytesDownloaded = bytesDownloaded, validator = validator)
        persist()
    }

    /** Updates only the `allowMetered` flag of an existing entry, leaving
     * every other field (including the resume state `updateProgress`
     * maintains) exactly as it is.
     *
     * This is the persisted half of "Download over cellular data anyway"
     * (whole-branch review finding C3): `DownloadEngine.runJob` re-reads
     * `allowMetered` from here before EVERY attempt, so the override has to
     * be durable, not a per-call argument. A targeted field update rather
     * than a read-modify-`put` at the call site, for the same reason
     * `updateProgress` is: a `put` of a metadata object read earlier could
     * roll back a concurrent progress persist. */
    fun updateAllowMetered(downloadId: Long, allowMetered: Boolean) = synchronized(writeLock) {
        val current = cache[downloadId] ?: return@synchronized
        if (current.allowMetered == allowMetered) return@synchronized
        cache[downloadId] = current.copy(allowMetered = allowMetered)
        persist()
    }

    /** Updates only the `paused` flag of an existing entry, leaving every
     * other field exactly as it is — same shape as [updateAllowMetered], for
     * the same reason: a targeted field update rather than a read-modify-
     * `put`, so this can't roll back a concurrent progress persist. */
    fun updatePaused(downloadId: Long, paused: Boolean) = synchronized(writeLock) {
        val current = cache[downloadId] ?: return@synchronized
        if (current.paused == paused) return@synchronized
        cache[downloadId] = current.copy(paused = paused)
        persist()
    }

    /** Drops any persisted entry whose downloadId isn't in `liveDownloadIds`
     * — defensive cleanup for an entry that somehow survived past its
     * download's own removal (e.g. a crash between the two). Called once
     * at DownloadEngine construction. */
    fun sweepOrphans(liveDownloadIds: Set<Long>) = synchronized(writeLock) {
        val stale = cache.keys.filter { it !in liveDownloadIds }
        if (stale.isEmpty()) return@synchronized
        stale.forEach { cache.remove(it) }
        persist()
    }

    fun allIds(): Set<Long> = cache.keys.toSet()

    private fun persist() {
        val obj = JSONObject()
        for ((id, metadata) in cache) {
            obj.put(id.toString(), toJson(metadata))
        }
        // commit(), NOT apply(): this store exists precisely so a download's
        // request metadata survives an abrupt process death (a Task-Manager
        // force-stop, the system reclaiming the process — see this class's doc
        // comment). apply() only guarantees the write reaches disk on an
        // orderly shutdown; an `am force-stop`/SIGKILL kills the process before
        // the async flush runs, silently losing any not-yet-flushed write. A
        // download that never made progress (e.g. one blocked_metered from the
        // start) persists exactly ONCE, at startDownload, so with apply() its
        // metadata simply vanished across a force-stop+relaunch — it never
        // appeared in listDownloads() and could not be force-resumed. commit()
        // writes synchronously, so the entry is durable before put() returns.
        // The callers are all infrequent (start/remove/user-action, plus the
        // deliberately throttled updateProgress), so the synchronous write is
        // not a hot path.
        prefs.edit().putString(KEY, obj.toString()).commit()
    }

    private fun toJson(m: DownloadRequestMetadata): JSONObject = JSONObject().apply {
        put("url", m.url)
        put("relativePath", m.relativePath)
        put("headers", m.headers?.let { headers -> JSONObject().apply { headers.forEach { (k, v) -> put(k, v) } } } ?: JSONObject.NULL)
        put("allowMetered", m.allowMetered)
        put("title", m.title ?: JSONObject.NULL)
        put("description", m.description ?: JSONObject.NULL)
        put("bytesDownloaded", m.bytesDownloaded)
        put("validator", m.validator ?: JSONObject.NULL)
        put("paused", m.paused)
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
            bytesDownloaded = obj.optLong("bytesDownloaded", 0),
            validator = if (obj.isNull("validator") || !obj.has("validator")) null else obj.getString("validator"),
            paused = obj.optBoolean("paused", false),
        )
    }

    companion object {
        private const val KEY = "requests"
    }
}
