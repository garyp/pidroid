package app.pidroid.plugins.downloader

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import okhttp3.Call
import okhttp3.Callback
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okio.buffer
import okio.sink
import org.json.JSONObject

data class DownloadEventSnapshot(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val reason: String?,
    val absolutePath: String?,
)

data class DownloadEntrySnapshot(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val absolutePath: String?,
)

/**
 * Process-local singleton (lives in the `:downloader` process — see the
 * design spec's Architecture section) owning the OkHttp transfer loop,
 * `DownloadRequestStore`, and classification. `DownloadUidtJobService`
 * (Task 5) calls into this on `onStartJob`; `DownloadEngineBindService`
 * (Task 5) relays this object's events over Messenger to the main
 * process.
 *
 * A plain Kotlin `object` rather than an injected instance: this mirrors
 * `AgentService`'s own use of process-local shared state (see
 * `docs/architecture/foreground-service.md`) — there is exactly one
 * `:downloader` process, so a singleton correctly models "the one engine
 * this process runs," and both `DownloadUidtJobService` and
 * `DownloadEngineBindService` need to reach the SAME in-memory state
 * (in-flight OkHttp `Call`s, listeners) without their own IPC layer
 * between them (they're in the same process — no IPC needed there at
 * all).
 */
object DownloadEngine {
    private lateinit var appContext: Context
    private lateinit var requestStore: DownloadRequestStore
    private lateinit var completedPrefs: SharedPreferences

    // Default OkHttpClient() uses a 10s read timeout, which spuriously
    // fails exactly the large-file/weak-connection downloads this engine
    // exists for. Generous, explicit timeouts; no overall callTimeout
    // (0 = disabled) because a legitimate large download can legitimately
    // take far longer than any fixed ceiling — the read/connect timeouts
    // below already guard against a truly stalled socket.
    private val client = OkHttpClient.Builder()
        .connectTimeout(30, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(60, TimeUnit.SECONDS)
        .callTimeout(0, TimeUnit.SECONDS)
        .build()
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val listeners = ConcurrentHashMap.newKeySet<(DownloadEventSnapshot) -> Unit>()
    private val activeCalls = ConcurrentHashMap<Long, Call>()
    private val phases = ConcurrentHashMap<Long, TransferPhase>()
    private val totalBytesById = ConcurrentHashMap<Long, Long>()

    /** Why a downloadId's current/next OkHttp callback firing should be
     * treated as a deliberate stop, not a real failure — see the class
     * doc on cancellation for why the Call itself isn't enough signal on
     * its own. `CANCEL` covers cancelDownload/forceRestart, which are
     * about to discard (or have already discarded) the temp file and/or
     * persisted resume state, so the streaming loop must NOT persist
     * progress on its way out (that would race the discard and could
     * resurrect stale bytesDownloaded after a forceRestart's reset).
     * `ABORT` covers abortAttempt, whose entire point is the opposite —
     * preserve progress for a later resume — so the streaming loop DOES
     * persist `written` before stopping for that reason. Entries are
     * removed as soon as they're observed (by attempt() starting a fresh
     * try, or by the callback/streaming loop that consumes the flag), so
     * this stays bounded by in-flight stops, not by every downloadId
     * ever stopped. */
    private enum class StopReason { CANCEL, ABORT }
    private val stoppedDownloads = ConcurrentHashMap<Long, StopReason>()

    /** In-memory record of a download's final resting place, kept after
     * `requestStore.remove()` runs on completion so `listDownloads()` can
     * still report it as complete (see the class doc on the bind/snapshot
     * reattachment path) until the caller explicitly removes it.
     * Persisted to `completedPrefs` (loaded back in `init()`) specifically
     * because it must survive a `:downloader` process restart: the design
     * spec names "app not running when a download completes, reconciles
     * via snapshot-on-bind on next launch" as the NORMAL case, not an
     * edge case, and the UI consumer (LocalModelSection.tsx's `boot()`)
     * has no on-disk fallback of its own — an entry missing from
     * `listDownloads()` reads as "not downloaded" and triggers a
     * needless re-download of a file that's already complete on disk. */
    private val completedInfo = ConcurrentHashMap<Long, Pair<String, Long>>()

    private val nextId = AtomicLong(1)
    @Volatile private var initialized = false

    private const val TAG = "DownloadEngine"
    private const val TEMP_SUFFIX = ".pidroid-download-tmp"
    private const val COMPLETED_PREFS_NAME = "pidroid_downloader_completed"
    private const val COMPLETED_KEY = "completed"
    /** Throttle for persisting progress to DownloadRequestStore — see the
     * design spec: a process kill between persists loses at most this
     * much resume precision, never correctness. */
    private const val PROGRESS_PERSIST_INTERVAL_BYTES = 1_000_000L

    fun init(context: Context) {
        if (initialized) return
        synchronized(this) {
            if (initialized) return
            appContext = context.applicationContext
            requestStore = DownloadRequestStore(appContext)
            completedPrefs = appContext.getSharedPreferences(COMPLETED_PREFS_NAME, Context.MODE_PRIVATE)
            completedInfo.putAll(loadCompletedInfo())
            // Every persisted completed entry needs a matching in-memory
            // phase, since listDownloads()/emitCurrentState key off
            // `phases`, not `completedInfo`, to decide whether an id is
            // in the COMPLETE branch.
            completedInfo.keys.forEach { phases[it] = TransferPhase.COMPLETE }
            // Seed the id counter from what's already known -- nextId is
            // process-local and the :downloader process gets killed
            // routinely (that's the whole reason for UIDT + persistence),
            // so without this the first startDownload() after a restart
            // can hand out an id that collides with a still-live OR a
            // still-remembered-as-complete download.
            val maxKnownId = maxOf(requestStore.allIds().maxOrNull() ?: 0L, completedInfo.keys.maxOrNull() ?: 0L)
            nextId.set(maxKnownId + 1)
            try {
                reconcileOnBoot()
            } catch (e: Exception) {
                // Best-effort cleanup only — nothing waits on this
                // succeeding. Same posture as DownloaderPlugin.kt's own
                // constructor-time orphan sweep: a failure here must not
                // crash engine init (which would leave `initialized`
                // false and make the engine permanently unusable, since
                // every future init() call would re-hit the same
                // failure) -- degrade gracefully instead. A failed
                // reconcile just means some stale entries or orphaned
                // temp files linger until the next successful boot.
            }
            initialized = true
        }
    }

    fun addListener(listener: (DownloadEventSnapshot) -> Unit) = listeners.add(listener)
    fun removeListener(listener: (DownloadEventSnapshot) -> Unit) { listeners.remove(listener) }

    fun getDownloadsRoot(): File = File(appContext.getExternalFilesDir(null), "downloads")

    fun startDownload(
        url: String,
        relativePath: String,
        headers: Map<String, String>?,
        allowMetered: Boolean,
        title: String?,
        description: String?,
    ): Long {
        // Defensive containment check -- see isRelativePathContained's doc.
        require(isRelativePathContained(relativePath)) {
            "invalid relativePath: resolves outside the downloads root"
        }
        val id = nextId.getAndIncrement()
        val metadata = DownloadRequestMetadata(url, relativePath, headers, allowMetered, title, description)
        requestStore.put(id, metadata)
        phases[id] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, id)
        emitCurrentState(id)
        return id
    }

    /** True resume: does NOT touch persisted bytesDownloaded/validator —
     * the next attempt (via UidtScheduler -> attempt()) reads them as-is
     * from requestStore and sends Range/If-Range per RangeResume.kt. */
    fun forceResume(downloadId: Long): Long? {
        if (requestStore.get(downloadId) == null) return null
        phases[downloadId] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, downloadId)
        emitCurrentState(downloadId)
        return downloadId
    }

    /** Discards resume state and the partial temp file, then re-attempts
     * from byte 0 — the data-loss-warning path (see LocalModelSection.tsx
     * Task 8 for the UI-side warning). */
    fun forceRestart(downloadId: Long): Long? {
        val original = requestStore.get(downloadId) ?: return null
        // If an attempt is currently streaming into the temp file we're
        // about to delete, stop it first -- otherwise the in-flight write
        // loop keeps writing to a now-unlinked file and, worse, its
        // eventual failure/rename path fires a spurious event for a
        // download the caller just explicitly restarted out from under.
        // CANCEL (not ABORT): this is a destructive reset, so the
        // streaming loop must NOT persist progress on its way out.
        stoppedDownloads[downloadId] = StopReason.CANCEL
        activeCalls.remove(downloadId)?.cancel()
        tempFile(original.relativePath).delete()
        requestStore.put(downloadId, original.copy(bytesDownloaded = 0, validator = null))
        phases[downloadId] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, downloadId)
        emitCurrentState(downloadId)
        return downloadId
    }

    fun cancelDownload(downloadId: Long) {
        stoppedDownloads[downloadId] = StopReason.CANCEL
        activeCalls.remove(downloadId)?.cancel()
        requestStore.get(downloadId)?.let { tempFile(it.relativePath).delete() }
        requestStore.remove(downloadId)
        phases.remove(downloadId)
        totalBytesById.remove(downloadId)
        if (completedInfo.remove(downloadId) != null) persistCompletedInfo()
        UidtScheduler.cancelJob(appContext, downloadId)
    }

    fun removeDownload(downloadId: Long) = cancelDownload(downloadId)

    /**
     * Stops any in-flight OkHttp call for this download WITHOUT
     * discarding its resume state, persisted metadata, or partial temp
     * file — unlike `cancelDownload`/`removeDownload`, which are the
     * user-facing "give up on this download" verbs. Intended for
     * `DownloadUidtJobService.onStopJob` (Task 5): when the system
     * revokes the UIDT job (e.g. a lost network constraint), the engine
     * must release the socket promptly but expects a LATER `runJob` for
     * the same downloadId to resume exactly where this attempt left off.
     */
    fun abortAttempt(downloadId: Long) {
        val phase = phases[downloadId]
        // A download that's already COMPLETE (or a terminal
        // PERMANENT_FAILURE) must never be reset back to NOT_ATTEMPTED —
        // there's a narrow window between the transfer handler setting
        // COMPLETE and removing the Call from activeCalls where this
        // function's old Call-presence-only guard could still pass and
        // clobber a just-finished download's phase (and, since completion
        // already removed the requestStore entry, make it vanish from
        // listDownloads() entirely). This check narrows that window; it
        // is not a full fix for the underlying check-then-act race
        // (phases/activeCalls are plain concurrent maps, not guarded by a
        // single lock across the whole state transition) but the
        // remaining window is the two-map-read gap immediately below, not
        // the whole attempt.
        if (phase == TransferPhase.COMPLETE || phase == TransferPhase.PERMANENT_FAILURE) return
        if (activeCalls[downloadId] == null && phase != TransferPhase.RUNNING) return
        stoppedDownloads[downloadId] = StopReason.ABORT
        activeCalls.remove(downloadId)?.cancel()
        phases[downloadId] = TransferPhase.NOT_ATTEMPTED
        emitCurrentState(downloadId)
    }

    fun listDownloads(): List<DownloadEntrySnapshot> =
        (requestStore.allIds() + phases.keys + completedInfo.keys).distinct().mapNotNull { id ->
            val phase = phases[id] ?: TransferPhase.NOT_ATTEMPTED
            if (phase == TransferPhase.COMPLETE) {
                // Completion removes the requestStore entry (see
                // handleResponseInner), so a completed download is
                // reconstructed from completedInfo/totalBytesById instead
                // of requestStore -- otherwise it would vanish from this
                // list the instant it finished, breaking the bind/
                // snapshot reattachment path a later task depends on.
                val info = completedInfo[id]
                val total = info?.second ?: totalBytesById[id] ?: 0L
                return@mapNotNull DownloadEntrySnapshot(
                    downloadId = id,
                    status = "complete",
                    bytesDownloaded = total,
                    totalBytes = total,
                    absolutePath = info?.first,
                )
            }
            val metadata = requestStore.get(id) ?: return@mapNotNull null
            DownloadEntrySnapshot(
                downloadId = id,
                status = classify(phase, metadata.allowMetered, currentMeteredAvailability()),
                bytesDownloaded = metadata.bytesDownloaded,
                totalBytes = totalBytesById[id] ?: 0,
                absolutePath = null,
            )
        }

    /** Called by `DownloadUidtJobService.onStartJob` — runs one attempt
     * (which may itself be a resume) and reports completion back via
     * `onDone` so the caller can call `jobFinished(params,
     * wantsReschedule = needsReschedule)`. `needsReschedule` is true iff
     * the attempt ended in a state where a later retry could plausibly
     * succeed (network hiccup, 5xx, timeout) -- false for success,
     * deliberate cancellation, and permanent (4xx) failures. */
    fun runJob(downloadId: Long, onDone: (needsReschedule: Boolean) -> Unit) {
        if (phases[downloadId] == TransferPhase.RUNNING) {
            // Guard against two concurrent attempts on the same download
            // (e.g. a rapid double-tap on forceResume racing a JobScheduler
            // dispatch) -- the second caller is a no-op, not a failure.
            Log.w(TAG, "runJob($downloadId) called while an attempt is already RUNNING; ignoring")
            onDone(false)
            return
        }
        val metadata = requestStore.get(downloadId)
        if (metadata == null) {
            onDone(false)
            return
        }
        val availability = currentMeteredAvailability()
        if (availability == MeteredAvailability.NO_NETWORK ||
            (availability == MeteredAvailability.METERED_ONLY && !metadata.allowMetered)
        ) {
            // Pre-attempt check (design spec): don't waste a request:
            phases[downloadId] = TransferPhase.NOT_ATTEMPTED
            emitCurrentState(downloadId)
            onDone(true)
            return
        }
        phases[downloadId] = TransferPhase.RUNNING
        emitCurrentState(downloadId)
        attempt(downloadId, metadata, onDone)
    }

    private fun attempt(downloadId: Long, metadata: DownloadRequestMetadata, onDone: (Boolean) -> Unit) {
        // Clear any stale stop flag from a PREVIOUS attempt on this
        // downloadId before starting a fresh one.
        stoppedDownloads.remove(downloadId)
        val dest = finalFile(metadata.relativePath)
        val temp = tempFile(metadata.relativePath)
        dest.parentFile?.mkdirs()

        // metadata.bytesDownloaded is only as fresh as the last THROTTLED
        // persist (see PROGRESS_PERSIST_INTERVAL_BYTES), so after a
        // process kill it can diverge from what's actually durable on
        // disk in EITHER direction: ahead of it (buffered-but-unflushed
        // bytes lost with the process) or behind it (the common case --
        // persist lags real progress). Always trust the SMALLER of the
        // two as the true resume offset, and truncate the temp file down
        // to exactly that offset before requesting a resume from it --
        // otherwise the server's response (which starts at the offset we
        // ask for in the Range header) gets appended at the wrong file
        // position and silently corrupts everything after it.
        var offset = if (temp.exists() && metadata.bytesDownloaded > 0) {
            minOf(metadata.bytesDownloaded, temp.length())
        } else {
            0L
        }
        if (temp.exists() && temp.length() != offset) {
            try {
                RandomAccessFile(temp, "rw").use { it.setLength(offset) }
            } catch (e: IOException) {
                // Can't trust the temp file's on-disk state if we can't
                // even truncate it (unwritable parent, storage unmounted,
                // etc.) -- fall all the way back to a fresh download
                // rather than requesting a Range for an offset we can't
                // guarantee the file actually starts clean at.
                Log.w(TAG, "Download $downloadId: failed to truncate temp file to resume offset $offset; restarting this attempt from scratch", e)
                temp.delete()
                offset = 0L
            }
        }
        val resumeState = if (offset > 0) ResumeState(offset, metadata.validator) else null
        val resumeHeaders = buildResumeHeaders(resumeState)
        val requestedResume = resumeHeaders.isNotEmpty()

        val call = try {
            val builder = Request.Builder().url(metadata.url)
            metadata.headers?.forEach { (k, v) -> builder.addHeader(k, v) }
            resumeHeaders.forEach { (k, v) -> builder.addHeader(k, v) }
            client.newCall(builder.build())
        } catch (e: IllegalArgumentException) {
            // Malformed URL or header value in persisted metadata --
            // retrying the identical request would fail identically.
            Log.e(TAG, "Download $downloadId has an invalid URL or headers", e)
            phases[downloadId] = TransferPhase.PERMANENT_FAILURE
            emitCurrentState(downloadId, reason = "INVALID_REQUEST")
            onDone(false)
            return
        }
        activeCalls[downloadId] = call
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                // Identity-aware removal: only remove OUR OWN Call from
                // activeCalls. If a newer attempt has already replaced
                // this entry (e.g. an abort+redispatch raced this
                // callback), a plain remove(downloadId) would delete the
                // NEWER attempt's tracking out from under it, breaking
                // later cancelDownload/abortAttempt calls for that newer
                // attempt.
                activeCalls.remove(downloadId, call)
                if (stoppedDownloads.remove(downloadId) != null) {
                    // cancelDownload/forceRestart/abortAttempt caused this
                    // (or raced with it) -- state already reflects that
                    // deliberate stop, so don't report it as a failure.
                    onDone(false)
                    return
                }
                Log.w(TAG, "Download $downloadId attempt failed before a response", e)
                phases[downloadId] = TransferPhase.FAILED_ATTEMPT
                emitCurrentState(downloadId)
                onDone(true)
            }

            override fun onResponse(call: Call, response: Response) {
                // Kept in activeCalls until the body is fully consumed
                // (removed in `finally`, not here) so cancelDownload/
                // abortAttempt can actually interrupt an in-flight
                // transfer, not just one still queued/connecting.
                var needsReschedule = false
                try {
                    needsReschedule = handleResponse(downloadId, metadata, response, requestedResume, temp, dest)
                } finally {
                    // Identity-aware removal -- see onFailure's comment.
                    activeCalls.remove(downloadId, call)
                    onDone(needsReschedule)
                }
            }
        })
    }

    /** Outer guard: nothing downstream of a single download's bad
     * response (malformed headers, a filesystem error surfacing as an
     * unchecked exception, etc.) should be able to crash the whole
     * `:downloader` process — see the class doc. Delegates the real work
     * to `handleResponseInner`. Returns whether the caller should treat
     * this as a retryable failure needing a reschedule. */
    private fun handleResponse(
        downloadId: Long,
        metadata: DownloadRequestMetadata,
        response: Response,
        requestedResume: Boolean,
        temp: File,
        dest: File,
    ): Boolean = try {
        handleResponseInner(downloadId, metadata, response, requestedResume, temp, dest)
    } catch (e: Exception) {
        Log.e(TAG, "Unexpected error handling response for download $downloadId", e)
        try {
            response.close()
        } catch (closeError: Exception) {
            // Already closed or unclosable -- nothing more we can do.
        }
        phases[downloadId] = TransferPhase.FAILED_ATTEMPT
        emitCurrentState(downloadId)
        true
    }

    private fun handleResponseInner(
        downloadId: Long,
        metadata: DownloadRequestMetadata,
        response: Response,
        requestedResume: Boolean,
        temp: File,
        dest: File,
    ): Boolean {
        if (!response.isSuccessful) {
            response.close()
            val terminal = response.code in 400..499
            Log.w(TAG, "Download $downloadId got HTTP ${response.code}")
            phases[downloadId] = if (terminal) TransferPhase.PERMANENT_FAILURE else TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId, reason = if (terminal) "HTTP_${response.code}" else null)
            return !terminal
        }
        val outcome = interpretResumeResponse(response.code, requestedResume)
        if (outcome == ResumeOutcome.FRESH_DOWNLOAD && temp.exists()) temp.delete()
        val body = response.body ?: run {
            Log.w(TAG, "Download $downloadId got a successful response with no body")
            phases[downloadId] = TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId)
            return true
        }
        val validator = response.header("ETag") ?: response.header("Last-Modified")
        val totalBytes = (if (outcome == ResumeOutcome.RESUMED) temp.length() else 0) + body.contentLength()
        totalBytesById[downloadId] = totalBytes
        var written = if (outcome == ResumeOutcome.RESUMED) temp.length() else 0
        var lastPersistedAt = written
        val append = outcome == ResumeOutcome.RESUMED
        try {
            temp.sink(append = append).buffer().use { sink ->
                body.source().use { source ->
                    val buffer = okio.Buffer()
                    var read: Long
                    while (source.read(buffer, 65536).also { read = it } != -1L) {
                        val stopReason = stoppedDownloads[downloadId]
                        if (stopReason != null) {
                            // cancelDownload/forceRestart/abortAttempt fired
                            // mid-transfer -- stop writing. For ABORT
                            // (abortAttempt), the whole point is to
                            // preserve resume state, so persist what we
                            // actually wrote THIS attempt (the sink's
                            // `use` block below flushes it to disk as part
                            // of unwinding this non-local return) before
                            // returning. For CANCEL (cancelDownload/
                            // forceRestart), the caller is about to
                            // discard/overwrite requestStore's entry
                            // itself, so persisting here would race that
                            // discard -- leave state exactly as the
                            // caller already set it.
                            stoppedDownloads.remove(downloadId)
                            if (stopReason == StopReason.ABORT) {
                                requestStore.updateProgress(downloadId, written, validator)
                            }
                            return false
                        }
                        sink.write(buffer, read)
                        written += read
                        if (written - lastPersistedAt >= PROGRESS_PERSIST_INTERVAL_BYTES) {
                            requestStore.updateProgress(downloadId, written, validator)
                            lastPersistedAt = written
                            emitCurrentState(downloadId, bytesOverride = written, totalOverride = totalBytes)
                        }
                    }
                }
            }
        } catch (e: Exception) {
            val stopReason = stoppedDownloads.remove(downloadId)
            if (stopReason != null) {
                if (stopReason == StopReason.ABORT) {
                    requestStore.updateProgress(downloadId, written, validator)
                }
                return false
            }
            Log.w(TAG, "Download $downloadId I/O error mid-transfer at byte $written", e)
            requestStore.updateProgress(downloadId, written, validator)
            phases[downloadId] = TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId, bytesOverride = written, totalOverride = totalBytes)
            return true
        }
        // Backstop for the resume-offset fix above: if the server told us
        // how many bytes to expect and what we actually wrote doesn't
        // match, don't rename over dest -- treat it as a failed (retryable)
        // attempt instead of silently reporting a truncated/corrupt file
        // as "complete".
        if (body.contentLength() >= 0 && written != totalBytes) {
            Log.w(TAG, "Download $downloadId size mismatch: wrote $written, expected $totalBytes")
            requestStore.updateProgress(downloadId, written, validator)
            phases[downloadId] = TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId, reason = "SIZE_MISMATCH", bytesOverride = written, totalOverride = totalBytes)
            return true
        }
        requestStore.updateProgress(downloadId, written, validator)
        if (!temp.renameTo(dest)) {
            dest.delete()
            if (!temp.renameTo(dest)) {
                Log.e(TAG, "Download $downloadId failed to rename temp file to final destination")
                phases[downloadId] = TransferPhase.FAILED_ATTEMPT
                emitCurrentState(downloadId)
                return true
            }
        }
        phases[downloadId] = TransferPhase.COMPLETE
        totalBytesById[downloadId] = written
        completedInfo[downloadId] = dest.absolutePath to written
        persistCompletedInfo()
        emitCurrentState(downloadId, bytesOverride = written, totalOverride = written, absolutePathOverride = dest.absolutePath)
        requestStore.remove(downloadId)
        return false
    }

    private fun emitCurrentState(
        downloadId: Long,
        reason: String? = null,
        bytesOverride: Long? = null,
        totalOverride: Long? = null,
        absolutePathOverride: String? = null,
    ) {
        val metadata = requestStore.get(downloadId)
        val phase = phases[downloadId] ?: return
        val status = classify(phase, metadata?.allowMetered ?: false, currentMeteredAvailability())
        val snapshot = DownloadEventSnapshot(
            downloadId = downloadId,
            status = status,
            bytesDownloaded = bytesOverride ?: metadata?.bytesDownloaded ?: 0,
            totalBytes = totalOverride ?: totalBytesById[downloadId] ?: 0,
            reason = if (status == "failed") reason else null,
            absolutePath = absolutePathOverride,
        )
        // Each listener dispatched independently: DownloadEngineBindService
        // (Task 5) relays these over a Messenger to the main process, and a
        // dead main process manifests as a RemoteException/DeadObjectException
        // thrown back into THIS thread -- one dead listener must not stop
        // this download's own state transitions, and must not crash the
        // whole :downloader process.
        listeners.forEach {
            try {
                it(snapshot)
            } catch (e: Exception) {
                Log.w(TAG, "Listener threw while handling event for download $downloadId", e)
            }
        }
    }

    private fun currentMeteredAvailability(): MeteredAvailability {
        val cm = appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as android.net.ConnectivityManager
        val network = cm.activeNetwork ?: return MeteredAvailability.NO_NETWORK
        val caps = cm.getNetworkCapabilities(network) ?: return MeteredAvailability.NO_NETWORK
        if (!caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
            return MeteredAvailability.NO_NETWORK
        }
        return if (caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) {
            MeteredAvailability.UNMETERED_AVAILABLE
        } else {
            MeteredAvailability.METERED_ONLY
        }
    }

    /**
     * Boot-time on-disk reconciliation (see the design spec's orphan-
     * reconciliation intent). Two things can go stale by the time the
     * `:downloader` process restarts, now that `DownloadRequestStore` --
     * not DownloadManager's own rows, as the pre-UIDT code reconciled
     * against -- is the sole source of truth for "what downloads exist":
     *
     * 1. A rename can have succeeded right before a crash that happened
     *    before `requestStore.remove()` ran -- the final file is already
     *    correct on disk, but requestStore still thinks the download is
     *    live. Promote those to COMPLETE and drop the stale entry --
     *    BUT only when there's no temp file sitting alongside it, since a
     *    temp file's presence means a (possibly newer) attempt is/was
     *    actively writing into this same relativePath -- e.g. the user
     *    re-downloading a model over an older copy at the same path,
     *    which is a real, named scenario in LocalModelSection.tsx. Ignoring
     *    that in-progress temp file and promoting on `dest.exists()`
     *    alone would silently discard the in-progress transfer's resume
     *    state (it gets swept as an "orphan" below, since its
     *    requestStore entry was just removed) and misreport the OLD file
     *    as the completed result.
     * 2. Leftover `.pidroid-download-tmp` files with no requestStore
     *    entry behind them at all (e.g. a cancelDownload whose temp.delete()
     *    failed, or a leftover from before this reconciliation existed) --
     *    delete them; nothing references them anymore. Compared by
     *    CANONICAL final-file path, not the raw relativePath string --
     *    two different (but both in-root, both valid) relativePath
     *    spellings of the same file (e.g. `models/foo.gguf` and
     *    `./models/foo.gguf`) must not cause a live download's temp file
     *    to look orphaned and get deleted.
     *
     * `DownloadRequestStore.sweepOrphans` is exercised here too, using the
     * requestStore's own id set as the live set: by this point every id
     * requestStore itself doesn't consider live has already been resolved
     * above, so the call is confirmatory rather than the primary
     * mechanism -- see (1)/(2) above for the reconciliation that actually
     * does something under the new store-is-the-source-of-truth model.
     *
     * Wrapped entirely in try/catch by the caller (`init()`) -- this is
     * best-effort startup cleanup, not something that may crash engine
     * initialization.
     */
    private fun reconcileOnBoot() {
        var promotedAny = false
        for (id in requestStore.allIds()) {
            val metadata = requestStore.get(id) ?: continue
            val dest = finalFile(metadata.relativePath)
            val temp = tempFile(metadata.relativePath)
            if (dest.exists() && !temp.exists()) {
                Log.i(TAG, "Download $id: final file already present on disk at boot (no in-progress temp file), promoting to COMPLETE")
                phases[id] = TransferPhase.COMPLETE
                completedInfo[id] = dest.absolutePath to dest.length()
                totalBytesById[id] = dest.length()
                requestStore.remove(id)
                promotedAny = true
            }
        }
        if (promotedAny) persistCompletedInfo()
        requestStore.sweepOrphans(requestStore.allIds())

        val liveFinalFilesCanonical = requestStore.allIds().mapNotNull { id ->
            requestStore.get(id)?.relativePath?.let { relativePath ->
                try {
                    finalFile(relativePath).canonicalPath
                } catch (e: IOException) {
                    null
                }
            }
        }.toSet()
        val root = getDownloadsRoot()
        if (!root.exists()) return
        root.walkTopDown()
            .filter { it.isFile && it.name.endsWith(TEMP_SUFFIX) }
            .forEach { tempCandidate ->
                val impliedFinalCanonical = try {
                    File(tempCandidate.path.removeSuffix(TEMP_SUFFIX)).canonicalPath
                } catch (e: IOException) {
                    // Can't reason about this file's identity -- leave it
                    // alone rather than risk deleting a live download's
                    // partial file on an unverifiable path.
                    Log.w(TAG, "Could not canonicalize ${tempCandidate.name} during orphan sweep; leaving it alone", e)
                    return@forEach
                }
                if (impliedFinalCanonical !in liveFinalFilesCanonical) {
                    Log.i(TAG, "Deleting orphaned temp file with no live download: ${tempCandidate.name}")
                    tempCandidate.delete()
                }
            }
    }

    private fun loadCompletedInfo(): Map<Long, Pair<String, Long>> {
        val raw = completedPrefs.getString(COMPLETED_KEY, null) ?: return emptyMap()
        return try {
            val obj = JSONObject(raw)
            val map = mutableMapOf<Long, Pair<String, Long>>()
            for (key in obj.keys()) {
                val entry = obj.getJSONObject(key)
                map[key.toLong()] = entry.getString("path") to entry.getLong("bytes")
            }
            map
        } catch (e: Exception) {
            // Corrupt/unreadable persisted state -- start empty rather
            // than crash the engine (same posture as DownloadRequestStore's
            // own init block).
            Log.w(TAG, "Failed to parse persisted completed-download info; starting empty", e)
            emptyMap()
        }
    }

    private fun persistCompletedInfo() {
        val obj = JSONObject()
        for ((id, info) in completedInfo) {
            obj.put(
                id.toString(),
                JSONObject().apply {
                    put("path", info.first)
                    put("bytes", info.second)
                },
            )
        }
        completedPrefs.edit().putString(COMPLETED_KEY, obj.toString()).apply()
    }

    /**
     * Defensive containment check mirroring `DownloaderPlugin.kt`'s
     * existing canonical-path validation in its `startDownload` command
     * (same technique: canonical-prefix, not a raw string test, so `..`,
     * `.`, and symlinks all resolve correctly, and it works on a path
     * that doesn't exist yet). `DownloaderPlugin.kt` is expected to
     * validate before ever calling into this engine (Task 6 wires that),
     * but DownloadEngine does not rely on that holding true forever --
     * this check runs here too, matching this plugin's existing
     * fail-closed security posture, so a future caller that skips
     * validation still cannot make DownloadEngine write outside its own
     * sandboxed downloads root.
     */
    private fun isRelativePathContained(relativePath: String): Boolean {
        val root = getDownloadsRoot()
        return try {
            val rootCanonical = root.canonicalPath
            val destCanonical = File(root, relativePath).canonicalPath
            destCanonical == rootCanonical || destCanonical.startsWith(rootCanonical + File.separator)
        } catch (e: IOException) {
            false
        }
    }

    private fun finalFile(relativePath: String) = File(getDownloadsRoot(), relativePath)
    private fun tempFile(relativePath: String) = File(finalFile(relativePath).path + TEMP_SUFFIX)
}
