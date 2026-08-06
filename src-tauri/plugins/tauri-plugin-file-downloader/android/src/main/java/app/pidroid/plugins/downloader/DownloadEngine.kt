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
 *
 * Notes for Task 5:
 * - `DownloadUidtJobService.onStartJob` should call `DownloadEngine.runJob(downloadId)
 *   { needsReschedule -> params.jobFinished(this, needsReschedule) }`.
 * - `DownloadUidtJobService.onStopJob` should call `DownloadEngine.abortAttempt(downloadId)`
 *   (not `cancelDownload`) so a lost UIDT constraint doesn't discard the user's resume
 *   progress — see `abortAttempt`'s own doc comment for what it does and does not discard.
 * - IMPORTANT: `abortAttempt` does not itself request a reschedule (there is no `onDone`
 *   callback in play for it — it's called from `onStopJob`, not from inside a `runJob`
 *   attempt) and does not call `UidtScheduler.scheduleJob` either. Resumption after a UIDT
 *   constraint loss depends ENTIRELY on `onStopJob`'s own return value: Task 5's
 *   `onStopJob` MUST return `true` (request a reschedule) for any job it stops via
 *   `abortAttempt`, or the download silently never resumes — the system will consider the
 *   job done and never call `onStartJob` for it again.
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
     * persist `written` before stopping for that reason.
     *
     * This flag is keyed by downloadId, NOT by attempt — so a stale
     * callback belonging to a SUPERSEDED attempt (attempt#1, after an
     * abort+redispatch already started attempt#2) can race attempt#2's
     * own startup cleanup for the SAME key. `activeCalls`' identity
     * (compared via `===` against the `Call` each callback closes over)
     * is the authoritative, per-attempt signal used alongside this flag
     * everywhere it matters — see `attempt()`'s callback and
     * `handleResponseInner`'s streaming loop. Entries here are removed as
     * soon as they're observed, so this stays bounded by in-flight stops,
     * not by every downloadId ever stopped. */
    private enum class StopReason { CANCEL, ABORT }
    private val stoppedDownloads = ConcurrentHashMap<Long, StopReason>()

    /** In-memory record of a download's final resting place, kept after
     * `requestStore.remove()` runs on completion so `listDownloads()` can
     * still report it as complete (see the class doc on the bind/snapshot
     * reattachment path) until the caller explicitly removes it.
     * Persisted to `completedPrefs` (loaded back in `init()`, and pruned
     * there against what's still actually on disk — see `loadCompletedInfo`)
     * specifically because it must survive a `:downloader` process restart:
     * the design spec names "app not running when a download completes,
     * reconciles via snapshot-on-bind on next launch" as the NORMAL case,
     * not an edge case, and the UI consumer (LocalModelSection.tsx's
     * `boot()`) has no on-disk fallback of its own — an entry missing from
     * `listDownloads()` reads as "not downloaded" and triggers a needless
     * re-download of a file that's already complete on disk. */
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
                // failure) -- degrade gracefully instead. Logged (not
                // silently swallowed) so a repeatedly-failing reconcile is
                // diagnosable from logcat/a bugreport; a failed reconcile
                // just means some stale entries or orphaned temp files
                // linger until the next successful boot.
                Log.e(TAG, "reconcileOnBoot failed; continuing with best-effort startup state", e)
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
        // A COMPLETED download has no requestStore entry (removed on
        // completion) -- its file lives at the path recorded in
        // completedInfo instead. Without this, removeDownload on a
        // finished download left the file on disk while dropping the
        // record entirely (a real regression vs. the old DownloadManager-
        // based code, which explicitly deleted the final file for a
        // STATUS_SUCCESSFUL row).
        completedInfo.remove(downloadId)?.let { (path, _) ->
            val file = File(path)
            if (file.exists() && !file.delete()) {
                Log.w(TAG, "Download $downloadId: failed to delete completed file at $path during removeDownload")
            }
            persistCompletedInfo()
        }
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
     * See the class doc's "Notes for Task 5" for the `onStopJob` return
     * value this depends on.
     */
    fun abortAttempt(downloadId: Long) {
        // Atomic compare-and-swap: only transitions RUNNING -> NOT_ATTEMPTED,
        // and only if the phase is STILL exactly RUNNING at the moment of
        // the swap. This fully closes (not just narrows) the race with a
        // just-finished download: if COMPLETE/PERMANENT_FAILURE/
        // FAILED_ATTEMPT has already landed by the time this runs, the CAS
        // simply fails and abortAttempt is a no-op, rather than the old
        // check-then-set sequence (read phase, read activeCalls, THEN
        // write) which could still act on a stale read taken before the
        // real transition landed.
        if (!phases.replace(downloadId, TransferPhase.RUNNING, TransferPhase.NOT_ATTEMPTED)) return
        stoppedDownloads[downloadId] = StopReason.ABORT
        activeCalls.remove(downloadId)?.cancel()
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
                // Identity-aware guard: activeCalls[downloadId] is the
                // authoritative "who is the current attempt" signal,
                // independent of the (downloadId-keyed, so racy across
                // attempts) stoppedDownloads flag below. If a NEWER
                // attempt has already taken over this downloadId's slot
                // (abort+redispatch can legitimately do this before this
                // stale callback fires), this callback must recognize
                // it's stale and no-op entirely -- NOT touch phases,
                // which by now belongs to the newer attempt. Relying on
                // stoppedDownloads alone here is not enough: the newer
                // attempt's own startup (see the top of this function)
                // clears that SAME downloadId-keyed flag, so a late,
                // stale callback can lose the race to observe it.
                val currentCall = activeCalls[downloadId]
                if (currentCall != null && currentCall !== call) {
                    Log.w(TAG, "Download $downloadId: ignoring onFailure from a superseded attempt")
                    onDone(false)
                    return
                }
                // Identity-aware removal: only remove OUR OWN Call.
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
                // Same identity guard as onFailure -- see its comment.
                val currentCall = activeCalls[downloadId]
                if (currentCall != null && currentCall !== call) {
                    Log.w(TAG, "Download $downloadId: ignoring onResponse from a superseded attempt")
                    try {
                        response.close()
                    } catch (closeError: Exception) {
                        // Already closed or unclosable -- nothing more we can do.
                    }
                    onDone(false)
                    return
                }
                // Kept in activeCalls until the body is fully consumed
                // (removed in `finally`, not here) so cancelDownload/
                // abortAttempt can actually interrupt an in-flight
                // transfer, not just one still queued/connecting.
                var needsReschedule = false
                try {
                    needsReschedule = handleResponse(downloadId, metadata, response, requestedResume, temp, dest, call)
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
     * this as a retryable failure needing a reschedule. `call` is this
     * attempt's own Call, threaded through so the streaming loop can tell
     * a genuine stop-and-preserve-progress case (abort, or superseded by
     * a newer attempt) apart from a real transfer failure — see
     * `handleResponseInner`'s streaming loop. */
    private fun handleResponse(
        downloadId: Long,
        metadata: DownloadRequestMetadata,
        response: Response,
        requestedResume: Boolean,
        temp: File,
        dest: File,
        call: Call,
    ): Boolean = try {
        handleResponseInner(downloadId, metadata, response, requestedResume, temp, dest, call)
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
        call: Call,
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
                        // Two independent stop signals, checked every chunk:
                        // (1) stoppedDownloads -- the cooperative flag set by
                        // cancelDownload/forceRestart/abortAttempt for THIS
                        // downloadId. Racy across attempts on its own (a
                        // newer attempt's own startup can clear this SAME
                        // downloadId-keyed flag before this attempt observes
                        // it -- see attempt()'s onFailure comment), so:
                        // (2) supersededByNewerAttempt -- activeCalls no
                        // longer pointing at OUR call is the per-ATTEMPT,
                        // non-racy signal. The only way a genuinely newer
                        // attempt can exist for this downloadId while this
                        // one is still streaming is abort+redispatch (the
                        // duplicate-attempt guard in runJob blocks any other
                        // path), so being superseded is treated the same as
                        // an explicit ABORT for progress-persistence purposes.
                        val stopReason = stoppedDownloads.remove(downloadId)
                        val supersededByNewerAttempt = activeCalls[downloadId]?.let { it !== call } ?: false
                        if (stopReason != null || supersededByNewerAttempt) {
                            if (stopReason == StopReason.ABORT || supersededByNewerAttempt) {
                                // Preserve progress -- the sink's `use` block
                                // flushes buffered-but-not-yet-disk bytes to
                                // the temp file as part of unwinding this
                                // non-local return, so `written` is durable
                                // on disk by the time this call runs.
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
            val supersededByNewerAttempt = activeCalls[downloadId]?.let { it !== call } ?: false
            if (stopReason != null || supersededByNewerAttempt) {
                if (stopReason == StopReason.ABORT || supersededByNewerAttempt) {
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
        // Synchronous (commit(), not apply()): this is the write Finding 6
        // is about -- durability across a process kill -- so it must be on
        // disk before this function returns, not queued for an async
        // write-behind that a kill immediately after could still lose.
        persistCompletedInfo(synchronous = true)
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
     *    live. Promote those to COMPLETE and drop the stale entry -- but
     *    ONLY when ALL of: `dest.exists()`, `!temp.exists()`, AND
     *    `metadata.bytesDownloaded > 0 && metadata.bytesDownloaded ==
     *    dest.length()` hold. `!temp.exists()` alone is not enough: it
     *    only signals "not currently streaming" once `temp.sink(...)` has
     *    actually opened (i.e. after the first response byte arrives) --
     *    a download that's QUEUED but hasn't started its first attempt
     *    yet (blocked on `allowMetered=false`, or the process restarted
     *    before the job ever dispatched) has no temp file EITHER, so
     *    `dest.exists() && !temp.exists()` alone would still wrongly
     *    promote a queued re-download over an older file at the same
     *    relativePath and silently drop the queued download. The extra
     *    `bytesDownloaded == dest.length()` check is true exactly in the
     *    genuine crash-after-rename-before-remove case this is meant to
     *    catch (handleResponseInner persists the exact final `written`
     *    count right before the rename it's paired with) and false for a
     *    freshly-queued download (bytesDownloaded is still its 0 default).
     * 2. Leftover `.pidroid-download-tmp` files with no requestStore
     *    entry behind them at all (e.g. a cancelDownload whose temp.delete()
     *    failed, or a leftover from before this reconciliation existed) --
     *    delete them; nothing references them anymore. Compared by
     *    CANONICAL final-file path, not the raw relativePath string --
     *    two different (but both in-root, both valid) relativePath
     *    spellings of the same file (e.g. `models/foo.gguf` and
     *    `./models/foo.gguf`) must not cause a live download's temp file
     *    to look orphaned and get deleted. If ANY live entry's path can't
     *    be canonicalized, the WHOLE sweep is skipped for this boot
     *    (fails closed) rather than silently excluding just that one
     *    entry from the protected set -- excluding it would let its own
     *    temp file look orphaned and get deleted, the exact outcome this
     *    canonicalization exists to prevent.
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
            val looksGenuinelyComplete = dest.exists() && !temp.exists() &&
                metadata.bytesDownloaded > 0 && metadata.bytesDownloaded == dest.length()
            if (looksGenuinelyComplete) {
                Log.i(TAG, "Download $id: final file already present on disk at boot and matches persisted byte count, promoting to COMPLETE")
                phases[id] = TransferPhase.COMPLETE
                completedInfo[id] = dest.absolutePath to dest.length()
                totalBytesById[id] = dest.length()
                requestStore.remove(id)
                promotedAny = true
            }
        }
        if (promotedAny) persistCompletedInfo()
        requestStore.sweepOrphans(requestStore.allIds())

        val liveFinalFilesCanonical = mutableSetOf<String>()
        var liveCanonicalizationFailed = false
        for (id in requestStore.allIds()) {
            val relativePath = requestStore.get(id)?.relativePath ?: continue
            try {
                liveFinalFilesCanonical.add(finalFile(relativePath).canonicalPath)
            } catch (e: IOException) {
                Log.w(TAG, "Could not canonicalize live download $id's path during orphan sweep; skipping the whole temp-file sweep this boot to avoid deleting a live download's partial file", e)
                liveCanonicalizationFailed = true
            }
        }
        if (liveCanonicalizationFailed) return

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

    /** Loads `completedInfo` from `completedPrefs`, validating each entry
     * against disk: an entry whose file no longer exists (user cleared
     * it, an external delete, a `removeDownload` bug) must not resurrect
     * on every boot forever, since nothing else ever prunes it. Any
     * dropped entries are re-persisted immediately so the prune sticks. */
    private fun loadCompletedInfo(): Map<Long, Pair<String, Long>> {
        val raw = completedPrefs.getString(COMPLETED_KEY, null) ?: return emptyMap()
        val parsed = try {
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
            return emptyMap()
        }
        val valid = parsed.filterValues { (path, _) -> File(path).exists() }
        if (valid.size != parsed.size) {
            val staleIds = parsed.keys - valid.keys
            Log.w(TAG, "Dropping persisted completed-download entries whose file no longer exists on disk: $staleIds")
            writeCompletedInfo(valid, synchronous = false)
        }
        return valid
    }

    /** Persists the live in-memory `completedInfo` map. `synchronous =
     * true` uses `SharedPreferences.Editor.commit()` instead of
     * `apply()` -- used ONLY by the completion write in
     * `handleResponseInner` (Finding 6's whole point is durability
     * across a process kill, and `apply()`'s async write-behind could
     * lose exactly that write to exactly the kind of process kill this
     * exists to survive). Every other caller (boot-time reconcile
     * promotions, cancel/remove pruning) stays on the default async
     * `apply()` -- consistent with the rest of this codebase's posture
     * (`DownloadRequestStore` also uses `apply()`); forcing every write
     * path synchronous isn't warranted for those. */
    private fun persistCompletedInfo(synchronous: Boolean = false) {
        writeCompletedInfo(completedInfo, synchronous)
    }

    private fun writeCompletedInfo(map: Map<Long, Pair<String, Long>>, synchronous: Boolean) {
        val obj = JSONObject()
        for ((id, info) in map) {
            obj.put(
                id.toString(),
                JSONObject().apply {
                    put("path", info.first)
                    put("bytes", info.second)
                },
            )
        }
        val editor = completedPrefs.edit().putString(COMPLETED_KEY, obj.toString())
        if (synchronous) editor.commit() else editor.apply()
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
