package app.pidroid.plugins.downloader

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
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
 * Why a stop was requested for ONE SPECIFIC transfer attempt.
 *
 * This is recorded on the [Attempt] object itself, never in a map keyed by
 * downloadId: a downloadId-keyed flag is shared by every attempt that
 * download ever makes, so a newer attempt's startup could consume (or a
 * stale attempt's callback could misread) a flag that belongs to a
 * different attempt entirely. Per-attempt, that whole class of race cannot
 * be expressed.
 *
 * - [CANCEL] — `cancelDownload`/`removeDownload`/`forceRestart`. The caller
 *   is about to discard (or has already discarded) the temp file and/or the
 *   persisted resume state, so the stopped attempt must NOT persist progress
 *   on its way out: that would race the discard and could resurrect a stale
 *   `bytesDownloaded` right after `forceRestart` reset it to 0. A CANCEL is
 *   ALWAYS a discard — it is never re-interpreted as an ABORT for any
 *   reason, including the attempt also being superseded (see [StopAction]).
 * - [ABORT] — `abortAttempt` (Task 5's `onStopJob`), whose entire point is
 *   the opposite: stop the socket but preserve progress for a later resume,
 *   so the stopped attempt DOES persist `written` before returning.
 */
internal enum class StopReason { CANCEL, ABORT }

/** What a stopped (or otherwise no-longer-authoritative) attempt must do
 * with the bytes it has written so far. [DISCARD] means "write nothing at
 * all" — not the progress, not the phase, not an event; [PRESERVE] means
 * "persist `written` so a later attempt can resume from it, but still touch
 * nothing else." */
internal enum class StopAction { DISCARD, PRESERVE }

/**
 * One transfer attempt for one download. Created by
 * [DownloadState.beginAttempt], which also assigns the monotonically
 * increasing [seq] — the single, unambiguous answer to "am I still the
 * current attempt for this download?" (`seq == latestSeq`). Because [seq]
 * only ever increases and is never cleared, that check has no null/absent
 * case and can never flip back to "current" the way a nullable
 * `activeCalls[downloadId]` lookup could.
 */
internal class Attempt(val seq: Long) {
    /** Published by [DownloadState.publishCall] once the request is built,
     * so a stop that lands BEFORE the call exists is still honored (the
     * attempt is never enqueued) and a stop that lands after it can reach
     * the socket. */
    @Volatile var call: Call? = null
    @Volatile var stopReason: StopReason? = null
}

/** A finished download's resting place, kept after its `requestStore` entry
 * is removed so `listDownloads()` can still report it. */
internal data class CompletedRecord(val absolutePath: String, val bytes: Long)

/**
 * ALL mutable state for one download, in one place.
 *
 * This replaces the five independently-mutable, downloadId-keyed maps this
 * engine used to carry (`activeCalls`, `phases`, `totalBytesById`,
 * `stoppedDownloads`, `completedInfo`). Those expressed "which attempt is
 * the current one for this download" three incompatible ways — `Call`
 * reference identity, a downloadId-keyed enum flag, and a phase
 * compare-and-set — each with different null/absent semantics, and each
 * could drift out of sync with the others across an attempt boundary. Three
 * successive rounds of fixing them one map at a time each closed one hole
 * and opened the next map's version of the same hole.
 *
 * The two invariants that make that class of bug unrepresentable here:
 *
 * 1. **One attempt slot per download.** [beginAttempt] hands out an
 *    [Attempt] only when no other attempt is in flight, and the slot is
 *    released only in the OkHttp callback's `finally` — i.e. AFTER the
 *    response body has been fully streamed. So a second attempt for the
 *    same downloadId cannot even start while the first is still writing to
 *    the temp file. Every path that used to be able to produce a second
 *    concurrent attempt (`runJob` dispatched twice, `forceResume`,
 *    `forceRestart` — the latter two set the phase to NOT_ATTEMPTED and
 *    schedule a job, walking straight past a phase-based duplicate guard)
 *    now funnels through this one atomic slot acquisition instead of
 *    through a phase check that can be raced. Note the scope: this is
 *    exclusivity per downloadId. Two DIFFERENT downloadIds aimed at the
 *    same `relativePath` would each hold a valid slot of their own and
 *    still collide on the file, so per-FILE exclusivity is enforced
 *    separately, at the only place a new downloadId is minted — see
 *    `DownloadEngine.registerDownload`.
 * 2. **Monotone attempt identity.** Every attempt carries a strictly
 *    increasing [Attempt.seq]; [isCurrent] compares it against [latestSeq].
 *    Once superseded, always superseded — the signal cannot transiently
 *    read "not superseded" the way `activeCalls[downloadId] == null` could
 *    in the window between a stop nulling the map entry and the next
 *    attempt repopulating it.
 *
 * Everything compound (the phase CAS, slot acquire/release, stop-and-cancel,
 * completion) is `@Synchronized` on this object. Nothing here holds the
 * lock across network or file I/O: `Call.cancel()` is a non-blocking flag
 * flip plus a socket close, and the completion path does its rename BEFORE
 * taking the lock (see [markComplete]).
 *
 * `internal` rather than private (as are [Attempt], [StopReason],
 * [StopAction] and [CompletedRecord]) purely so `DownloadStateTest` can
 * exercise this state machine directly: it is a pure JVM state machine with
 * no Android dependency (the only framework type in sight is a nullable
 * `okhttp3.Call` it calls `.cancel()` on), and AGP compiles the unit-test
 * source set as a friend module, so `internal` is visible from `src/test`.
 * Nothing outside this file and its test is meant to touch it — it is not
 * part of the engine's API.
 */
internal class DownloadState {
    private val seqCounter = AtomicLong(0)

    @Volatile private var phaseValue: TransferPhase = TransferPhase.NOT_ATTEMPTED
    @Volatile private var current: Attempt? = null
    /** Highest [Attempt.seq] ever handed out for this download. Monotone;
     * never reset, never cleared when an attempt finishes. */
    @Volatile private var latestSeq: Long = 0L
    /** Set once by [terminate] and never unset: the download has been
     * cancelled/removed outright, so no attempt of it may write anything
     * ever again (including completing a rename that would resurrect a file
     * the user just deleted). */
    @Volatile private var terminatedValue: Boolean = false

    @Volatile var totalBytes: Long = 0L
    @Volatile var completed: CompletedRecord? = null

    /** The byte count and wall-clock time of the last speed sample (see
     * [recordSpeedSample]) — the two inputs a NEW sample needs to compute a
     * delta against. Lives here rather than as a local in `runAttempt`'s
     * caller because it must survive across the throttled progress-tick
     * boundary: each tick only has "what did the previous tick see" to
     * diff against, and per-download in-memory state that survives between
     * throttled ticks (and across an attempt's own callback hops) is
     * exactly what this class already exists to hold — see the class doc's
     * rationale for why this is one object per downloadId rather than a
     * loose local. */
    @Volatile private var lastSpeedSampleBytes: Long = 0L
    @Volatile private var lastSpeedSampleTimeMs: Long = 0L

    /** Latest smoothed transfer rate for this download, bytes/second. Zero
     * until the current attempt's first throttled tick records a sample
     * (see [recordSpeedSample]) — `buildNotification` treats zero the same
     * as "no estimate yet" via `formatRemainingTime`'s own `<= 0` guard. */
    @Volatile var bytesPerSecond: Double = 0.0
        private set

    val phase: TransferPhase get() = phaseValue
    val terminated: Boolean get() = terminatedValue
    val hasAttemptInFlight: Boolean get() = current != null

    /** Resets the speed-sample baseline to `bytesAlreadyWritten` at
     * `nowMs` — called once at the start of each attempt (see
     * `runAttempt`/`handleResponseInner`), so the first throttled tick of
     * a NEW attempt computes a rate against THIS attempt's own start, not
     * a stale sample left over from a previous attempt. Without this, a
     * resume after an arbitrarily long pause/retry/backoff gap would
     * compute its first "rate" over that entire idle gap and report a
     * wildly wrong (near-zero) speed for one tick. */
    @Synchronized
    fun resetSpeedSample(bytesAlreadyWritten: Long, nowMs: Long) {
        lastSpeedSampleBytes = bytesAlreadyWritten
        lastSpeedSampleTimeMs = nowMs
        bytesPerSecond = 0.0
    }

    /** Records one throttled progress-tick sample and folds it into
     * [bytesPerSecond] via light exponential smoothing (30% new / 70%
     * previous) so the notification's displayed rate doesn't visibly jump
     * around between ticks that happen to land close together vs far
     * apart. Called at the SAME `PROGRESS_PERSIST_INTERVAL_BYTES`-gated
     * point `DownloadEngine` already persists progress at. A zero or
     * negative elapsed time (clock oddities) is a no-op for the rate but
     * still advances the sample baseline, so a later tick isn't computed
     * against a stale timestamp. */
    @Synchronized
    fun recordSpeedSample(writtenBytes: Long, nowMs: Long) {
        val elapsedSeconds = (nowMs - lastSpeedSampleTimeMs) / 1000.0
        if (elapsedSeconds > 0) {
            val instantRate = (writtenBytes - lastSpeedSampleBytes) / elapsedSeconds
            bytesPerSecond = if (bytesPerSecond <= 0.0) instantRate else (0.3 * instantRate + 0.7 * bytesPerSecond)
        }
        lastSpeedSampleBytes = writtenBytes
        lastSpeedSampleTimeMs = nowMs
    }

    @Synchronized
    fun setPhase(next: TransferPhase) {
        phaseValue = next
    }

    /** Atomic compare-and-set on the phase, for callers that must only act
     * if the phase is STILL exactly what they observed (see
     * `abortAttempt`). */
    @Synchronized
    fun compareAndSetPhase(expected: TransferPhase, next: TransferPhase): Boolean {
        if (phaseValue != expected) return false
        phaseValue = next
        return true
    }

    /** Acquires this download's single attempt slot. Returns null if the
     * download has been terminated, or if another attempt is already in
     * flight — the caller must then NOT start a transfer (see invariant 1
     * in this class's doc). */
    @Synchronized
    fun beginAttempt(): Attempt? {
        if (terminatedValue || current != null) return null
        val attempt = Attempt(seqCounter.incrementAndGet())
        current = attempt
        latestSeq = attempt.seq
        return attempt
    }

    /** Publishes an attempt's OkHttp [Call] so a later stop can cancel it.
     * Returns false if a stop already landed for this attempt (or the whole
     * download was terminated) while the request was being built — the
     * caller must not enqueue. Atomic against [stopCurrentAttempt]: either
     * the stop sees the call and cancels the socket, or this sees the stop
     * and the call is never made. There is no window in between. */
    @Synchronized
    fun publishCall(attempt: Attempt, call: Call): Boolean {
        if (attempt.stopReason != null || terminatedValue) return false
        attempt.call = call
        return true
    }

    /** Releases the attempt slot, if `attempt` still holds it. */
    @Synchronized
    fun finishAttempt(attempt: Attempt) {
        if (current === attempt) current = null
    }

    /** Resets the phase for a fresh dispatch, but only when no attempt is
     * in flight — so `forceResume` can never stomp a RUNNING phase (and
     * thereby smuggle a second concurrent attempt past the duplicate
     * guard). Returns false if an attempt is in flight, in which case the
     * download is already progressing and needs no new job. */
    @Synchronized
    fun requeueIfIdle(): Boolean {
        if (current != null) return false
        phaseValue = TransferPhase.NOT_ATTEMPTED
        return true
    }

    /** Marks the in-flight attempt (if any) as stopped for `reason` and
     * cancels its socket. Returns whether there was one.
     *
     * [StopReason.CANCEL] is ABSORBING: an attempt already marked CANCEL is
     * never downgraded to an ABORT. Both can legitimately target the same
     * attempt (a `forceRestart` the user just triggered, and an
     * `abortAttempt` from `onStopJob` as the system revokes the job at the
     * same moment), and the downgrade would hand progress-preserving
     * semantics to an attempt whose temp file and persisted resume state
     * have already been discarded — persisting its `written` afterwards
     * would resurrect a byte count for a file that no longer exists. The
     * other direction (ABORT then CANCEL) is a genuine upgrade and is
     * allowed. */
    @Synchronized
    fun stopCurrentAttempt(reason: StopReason): Boolean {
        val attempt = current ?: return false
        if (attempt.stopReason != StopReason.CANCEL) attempt.stopReason = reason
        attempt.call?.cancel()
        return true
    }

    /** Permanently terminates this download (cancel/remove). */
    @Synchronized
    fun terminate() {
        terminatedValue = true
        stopCurrentAttempt(StopReason.CANCEL)
    }

    fun isCurrent(attempt: Attempt): Boolean = attempt.seq == latestSeq

    /**
     * The single decision point every callback path uses: has this attempt
     * lost the right to keep going, and if so what may it still write?
     *
     * - Terminated, or superseded by a newer attempt: [StopAction.DISCARD].
     *   A superseded attempt must write NOTHING — not even progress. By the
     *   time a newer attempt exists it has already re-derived the resume
     *   offset from `min(persisted, temp.length())` and TRUNCATED the temp
     *   file to it, so this attempt's larger `written` no longer describes
     *   any file that exists; persisting it would be actively wrong, not
     *   merely redundant.
     * - Explicitly stopped: whatever that stop reason says
     *   ([StopReason.CANCEL] -> DISCARD, [StopReason.ABORT] -> PRESERVE).
     *   Note the ordering: a CANCEL is checked as a CANCEL and is never
     *   widened into "preserve progress" because the attempt happens to
     *   also be superseded.
     * - Otherwise null: carry on.
     */
    fun stopActionFor(attempt: Attempt): StopAction? {
        if (terminatedValue || !isCurrent(attempt)) return StopAction.DISCARD
        return when (attempt.stopReason) {
            StopReason.CANCEL -> StopAction.DISCARD
            StopReason.ABORT -> StopAction.PRESERVE
            null -> null
        }
    }

    /** Atomically records a successful completion. Returns false if the
     * download was terminated (cancelled/removed) in the meantime, in which
     * case the caller must undo its rename rather than resurrect a file the
     * user just asked to delete. */
    @Synchronized
    fun markComplete(record: CompletedRecord): Boolean {
        if (terminatedValue) return false
        phaseValue = TransferPhase.COMPLETE
        completed = record
        totalBytes = record.bytes
        return true
    }
}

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
 * Concurrency model: all per-download mutable state lives in one
 * [DownloadState] per downloadId (see that class's doc for the two
 * invariants — one attempt slot, monotone attempt identity — that make
 * "a stale attempt clobbers a newer one's state" unrepresentable rather
 * than merely detectable). `requestStore` remains the separate DURABLE
 * layer; `DownloadState` is the in-memory one.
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
 * - `runJob` reports `needsReschedule = true` when it declines to start because an attempt
 *   for that downloadId is still in flight (e.g. a job dispatched moments after a
 *   `forceRestart`, before the cancelled attempt's callback has unwound). Task 5 must honor
 *   that reschedule or such a download stalls until something else re-dispatches it.
 * - HEADS-UP: `PERMANENT_FAILURE` does NOT survive a `:downloader` process restart. The
 *   phase lives only in the in-memory [DownloadState]; `init()` re-seeds every persisted
 *   `requestStore` entry with a fresh state, i.e. `NOT_ATTEMPTED` (only COMPLETE is
 *   restored, from `completedPrefs`). So after a restart a permanently-failed download
 *   reads as "queued" with no job actually scheduled behind it — and because it then looks
 *   live again, a same-url retry through `startDownload` silently no-ops (it returns the
 *   existing id and schedules nothing; see `registerDownload`). Whoever builds Task 5/6
 *   needs to pick one: route retry-after-failure through `forceResume`, which DOES schedule
 *   a job and works in both cases, or persist the phase so the terminal state survives.
 *   Not fixed here: persisting the phase is a `DownloadRequestStore` schema change, which
 *   is Task 3's file and outside this task's scope.
 *
 * Note for Task 6 (the `DownloaderPlugin` command surface): `startDownload` throws
 * `IllegalArgumentException` for TWO distinct reasons, and they deserve different
 * handling at the command boundary:
 *  - the `relativePath` escapes the downloads root — a programming/security error, and
 *    the same rejection `DownloaderPlugin` already performs itself;
 *  - a still-live download already owns that `relativePath` for a DIFFERENT url — a
 *    recoverable conflict. The message names the owning downloadId; the caller can
 *    `cancelDownload` it and retry. Surfacing this as a generic failure would leave the
 *    UI unable to explain why the download it just requested never appeared.
 * `startDownload` does NOT throw for a duplicate of the same url — that returns the
 * existing downloadId (see its doc).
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

    /** The ONE id-keyed map of in-memory download state. See
     * [DownloadState]'s doc for why this replaced the five separate maps
     * (`activeCalls`, `phases`, `totalBytesById`, `stoppedDownloads`,
     * `completedInfo`) this engine used to keep in loose agreement.
     * `DownloadRequestStore` is deliberately still separate: it is the
     * durable persistence layer, with its own lifetime (entries are removed
     * on completion), not per-download runtime state. */
    private val states = ConcurrentHashMap<Long, DownloadState>()

    private val nextId = AtomicLong(1)
    /** Guards the check-and-register in [registerDownload] -- see its doc.
     * A dedicated lock rather than `this`, which [init] already uses. */
    private val startLock = Any()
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
            // Every persisted completed entry needs an in-memory state with
            // phase COMPLETE, since listDownloads()/emitCurrentState key off
            // the state's phase to decide whether an id takes the COMPLETE
            // branch — a loaded-but-not-re-seeded entry would silently not
            // surface.
            for ((id, record) in loadCompletedInfo()) {
                val state = stateFor(id)
                state.setPhase(TransferPhase.COMPLETE)
                state.completed = record
                state.totalBytes = record.bytes
                // Defensive, not load-bearing in the common case: a
                // completedPrefs entry is only ever written AFTER
                // handleResponseInner's own cancelNotification() call for
                // that same completion (see persist ordering there), so by
                // construction this id's notification should already be
                // gone. But now that DETACH (this task) means nothing OTHER
                // than an explicit cancelNotification() call ever removes a
                // notification, a boot-time re-seed of a terminal state is
                // exactly the kind of transition the terminal-point audit
                // calls for double-checking -- cheap and idempotent, so
                // there is no reason not to call it again here too.
                cancelNotification(id)
            }
            // Persisted-but-unfinished downloads get a state too (phase
            // NOT_ATTEMPTED), so events emitted for them after a process
            // restart aren't silently dropped by emitCurrentState's
            // "unknown download" guard.
            for (id in requestStore.allIds()) stateFor(id)
            // Seed the id counter from what's already known -- nextId is
            // process-local and the :downloader process gets killed
            // routinely (that's the whole reason for UIDT + persistence),
            // so without this the first startDownload() after a restart
            // can hand out an id that collides with a still-live OR a
            // still-remembered-as-complete download.
            nextId.set((states.keys.maxOrNull() ?: 0L) + 1)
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
            try {
                rescheduleLiveDownloads()
            } catch (e: Exception) {
                // Same best-effort posture as reconcileOnBoot above: a
                // failure here must not leave `initialized` false and make
                // the engine permanently unusable.
                Log.e(TAG, "rescheduleLiveDownloads failed; some downloads may not resume until retried", e)
            }
            initialized = true
        }
    }

    /**
     * Re-schedules a UIDT job for every persisted download that is still
     * live (whole-branch review finding I1).
     *
     * JobScheduler jobs are NOT persisted across a device reboot (this
     * engine deliberately does not use `JobInfo.Builder.setPersisted(true)`,
     * which would also require RECEIVE_BOOT_COMPLETED), and a
     * `:downloader`-process kill can likewise leave a persisted request with
     * no job behind it. Without this, such a download sits in `queued`
     * forever: it reads as live, so `startDownload` for the same file
     * returns its id and schedules nothing, and only an explicit
     * user-driven `forceResume` could ever revive it.
     *
     * `init()` is the right place because it runs whenever something binds
     * to or starts the `:downloader` process — in practice when the user
     * opens the app, which is exactly the "visible window" UIDT scheduling
     * requires. If a schedule is refused anyway, that download simply stays
     * queued and gets another chance on the next boot (or on an explicit
     * forceResume); nothing is rolled back here — unlike `startDownload`'s
     * failure path, these entries describe downloads the user already asked
     * for and must not be deleted just because they can't be dispatched
     * right now.
     *
     * COMPLETE and PERMANENT_FAILURE are skipped. (COMPLETE has no
     * requestStore entry at all by then; the check is kept for the same
     * defensive reason `listDownloads` keeps its own.)
     *
     * A download with `paused == true` is skipped too — see
     * [DownloadEngine.pauseDownload]. This is the mechanism that makes a
     * user pause survive an app/device restart: without this check, a
     * paused-but-live download would look exactly like any other
     * job-less-but-live entry above and get auto-rescheduled on the very
     * next boot, defeating the entire point of pausing.
     *
     * A download that ALREADY has a job (pending or executing) is skipped
     * too — see [UidtScheduler.isJobPending]. That is not just an
     * optimization: `init()` is called by `DownloadUidtJobService.onStartJob`
     * itself, and re-scheduling an id whose job is running would stop that
     * very job.
     */
    private fun rescheduleLiveDownloads() {
        for (id in requestStore.allIds()) {
            val metadata = requestStore.get(id) ?: continue
            val phase = states[id]?.phase ?: TransferPhase.NOT_ATTEMPTED
            if (phase == TransferPhase.COMPLETE || phase == TransferPhase.PERMANENT_FAILURE) continue
            if (metadata.paused) continue
            if (UidtScheduler.isJobPending(appContext, id)) continue
            Log.i(TAG, "Boot: download $id is live but has no job behind it; re-scheduling")
            if (!UidtScheduler.scheduleJob(appContext, id, metadata.allowMetered)) {
                Log.w(TAG, "Boot: could not re-schedule a job for live download $id; it stays queued until the next boot or an explicit resume")
            }
        }
    }

    fun addListener(listener: (DownloadEventSnapshot) -> Unit) = listeners.add(listener)
    fun removeListener(listener: (DownloadEventSnapshot) -> Unit) { listeners.remove(listener) }

    fun getDownloadsRoot(): File = File(appContext.getExternalFilesDir(null), "downloads")

    /**
     * Deletes orphaned files under the downloads-root-relative [relativeDir]
     * subtree, prunes directories left empty, and returns the number of files
     * deleted. Generic: the plugin has no notion of what kind of files these are
     * (models or anything else) — the caller owns [relativeDir] and supplies the
     * set of paths to keep.
     *
     * A file is KEPT iff its downloads-root-relative path is one of: a
     * [keepRelativePaths] entry (the caller's set of paths that should exist),
     * a currently-persisted download's final path, or a currently-persisted
     * download's in-flight `.pidroid-download-tmp` path (both read from
     * [requestStore], so a live/queued/paused download and its temp are never
     * touched regardless of which directory they live in). Everything else under
     * [relativeDir] is removed — including a stale `.pidroid-download-tmp` left
     * by an interrupted download that is no longer tracked.
     *
     * [relativeDir] must resolve to a STRICT subdirectory of the downloads root:
     * a value that would escape it (absolute, or containing `..`) OR that resolves
     * to the root itself (`""`, `"."`) is refused and nothing is swept — sweeping
     * the entire downloads root is never a supported operation.
     *
     * Runs synchronously on the caller's thread (the `:downloader` main looper for
     * the IPC path), so it is intended for reasonably small subtrees.
     */
    fun sweepOrphanedFiles(relativeDir: String, keepRelativePaths: Set<String>): Int {
        val root = getDownloadsRoot()
        val sweepDir = File(root, relativeDir)
        val rootCanon = root.canonicalFile
        val rootPrefix = rootCanon.path + File.separator
        // Containment guard: require a STRICT subdirectory of the downloads root.
        // Canonical-path comparison covers `..`, symlinks, and absolute inputs;
        // requiring the `rootPrefix` (root + separator) prefix ALSO refuses
        // relativeDir "" / "." (which resolve to the root itself). Sweeping the
        // whole downloads root is a footgun for a generic command and no caller
        // needs it.
        if (!sweepDir.canonicalFile.path.startsWith(rootPrefix)) {
            Log.w(TAG, "sweepOrphanedFiles: refusing to sweep '$relativeDir' (not a subdirectory of the downloads root)")
            return 0
        }
        if (!sweepDir.isDirectory) return 0

        val livePaths = requestStore.allIds().mapNotNull { requestStore.get(it)?.relativePath }
        val keep = keepRelativePaths + livePaths + livePaths.map { it + TEMP_SUFFIX }

        var deleted = 0
        // Bottom-up so a directory is visited only after its contents, letting
        // us prune it once emptied.
        sweepDir.walkBottomUp().forEach { f ->
            when {
                f == sweepDir -> Unit
                f.isFile -> {
                    val rel = f.relativeTo(root).invariantSeparatorsPath
                    // Defense-in-depth (mirrors sha256's per-file ensure_within_root):
                    // FileTreeWalk follows directory symlinks, so a symlinked dir
                    // inside the subtree could surface a file whose REAL location is
                    // outside the root. The keep check uses the structural `rel`, but
                    // the actual delete is gated on the canonical path staying in root,
                    // so we can never delete a target outside it.
                    if (rel !in keep) {
                        if (!f.canonicalFile.path.startsWith(rootPrefix)) {
                            Log.w(TAG, "sweepOrphanedFiles: skipping $rel (resolves outside the downloads root)")
                        } else if (f.delete()) {
                            deleted++
                            Log.i(TAG, "sweepOrphanedFiles: deleted orphan $rel")
                        } else {
                            Log.w(TAG, "sweepOrphanedFiles: could not delete $rel")
                        }
                    }
                }
                f.isDirectory -> {
                    if (f.listFiles()?.isEmpty() == true) f.delete()
                }
            }
        }
        return deleted
    }

    private const val NOTIFICATION_CHANNEL_ID = "pidroid_downloads"
    private var channelCreated = false

    fun ensureNotificationChannel() {
        if (channelCreated) return
        val manager = appContext.getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
        val channel = android.app.NotificationChannel(
            NOTIFICATION_CHANNEL_ID,
            "Downloads",
            android.app.NotificationManager.IMPORTANCE_LOW,
        )
        manager.createNotificationChannel(channel)
        channelCreated = true
    }

    /**
     * Builds the UIDT-required notification for one download: live
     * determinate/indeterminate progress, a `setSubText` percentage
     * (visible even when the notification is collapsed), and a
     * bytes/speed/remaining-time content line when that information is
     * available. Plain notification otherwise (default tap-to-open-app
     * behavior) — deep-linking into a specific screen is explicitly
     * deferred, see the design spec's Non-Goals.
     *
     * Reads everything it needs (title, `paused`, `bytesDownloaded` from
     * `requestStore`; `totalBytes`/`bytesPerSecond` from the in-memory
     * [DownloadState]) itself, rather than being handed a precomputed
     * snapshot — so every caller always builds from whatever this engine
     * currently knows, with no risk of a caller passing a stale snapshot.
     * There are two callers: `DownloadUidtJobService.onStartJob` (the
     * UIDT-required FIRST notification, via `setNotification()`) and the
     * refresh hook inside [emitCurrentState] (every later update, via
     * plain `NotificationManager.notify()` with the same id — see
     * [emitCurrentState]'s doc for why that is safe regardless of which of
     * the two established the notification first).
     *
     * Actions (Cancel/Pause/Resume) are computed internally, via
     * [actionsFor] — NOT accepted as a parameter. This function already
     * reads every other piece of the notification's content itself
     * specifically so no caller can pass something stale (see above); a
     * caller-supplied `actions` list would have been the one exception to
     * that, and with TWO callers (`DownloadUidtJobService.onStartJob` and
     * [emitCurrentState]'s refresh hook) a caller-supplied list is exactly
     * the kind of thing one of the two call sites could forget to update
     * in lockstep with the other — e.g. the very first notification
     * showing Pause/Cancel buttons that then silently vanish on the next
     * refresh. Computing internally makes that drift structurally
     * impossible: there is only one place either caller's action list can
     * come from. [actionsFor] builds its `PendingIntent`s against
     * [DownloadActionReceiver] — see that class's doc comment for the
     * collision-avoidance scheme and why the receiver lives in this same
     * `:downloader` process.
     *
     * Whole-branch review finding C2: this used to be `postNotification`,
     * which posted via `NotificationManager.notify()` unconditionally.
     * That is NOT what a user-initiated data transfer job requires — UIDT
     * requires `JobService.setNotification()` to be called on the
     * JobService object itself while the job executes, or the app gets an
     * explicit ANR within seconds on targetSdk 34+ and the job is stopped.
     * So this only BUILDS the `Notification` object; what a caller does
     * with it (`setNotification()` vs a plain refresh `notify()`) is up to
     * that caller. `DownloadUidtJobService.onStartJob` still unconditionally
     * calls `setNotification()` as the first thing it does for every job
     * dispatch, so that UIDT requirement is unaffected by anything here.
     */
    fun buildNotification(downloadId: Long): android.app.Notification {
        ensureNotificationChannel()
        val metadata = requestStore.get(downloadId)
        val state = states[downloadId]
        val baseTitle = metadata?.title ?: "Downloading"
        val paused = metadata?.paused ?: false
        val totalBytes = state?.totalBytes ?: 0L
        val bytesDownloaded = metadata?.bytesDownloaded ?: 0L
        val pct = formatPercent(bytesDownloaded, totalBytes)

        val builder = android.app.Notification.Builder(appContext, NOTIFICATION_CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setOngoing(true)

        if (paused) {
            // Nothing is actively transferring -- deliberately no
            // setProgress() call at all (leaving one off is how you get
            // NO progress bar, determinate or otherwise) and no speed/ETA
            // text, just what's on disk so far. Title stays plain (not
            // "$baseTitle — Paused") since the content text already says
            // "Paused" -- saying it in both would be redundant in the same
            // collapsed notification.
            builder.setContentTitle(baseTitle)
            builder.setContentText(pausedContentText(bytesDownloaded, totalBytes))
        } else {
            builder.setContentTitle(baseTitle)
            // Determinate once a Content-Length has told us the total;
            // indeterminate before that (or for a genuinely
            // Content-Length-less response) -- see formatPercent's own
            // "0/unknown total" convention.
            val indeterminate = totalBytes <= 0
            builder.setProgress(100, pct ?: 0, indeterminate)
            builder.setContentText(runningContentText(bytesDownloaded, totalBytes, state?.bytesPerSecond ?: 0.0))
        }
        pct?.let { builder.setSubText("$it%") }
        actionsFor(downloadId, paused).forEach { builder.addAction(it) }
        return builder.build()
    }

    /**
     * Cancel is always present. Pause/Resume are mutually exclusive: Resume
     * when `paused`, Pause otherwise.
     *
     * Notably NOT special-cased per-phase (`blocked_metered`/
     * `blocked_no_network`/`retrying`/`queued` all still get a Pause
     * button, same as `running`): `pauseDownload` already handles all of
     * those safely — it cancels a scheduled-but-not-yet-running UIDT job
     * and marks the download paused regardless of whether an attempt is
     * actually mid-transfer (see its own doc comment) — and "stop trying,
     * I'll resume manually" is a reasonable thing for a Pause tap to mean
     * on a blocked/queued download. It also would not be reachable in
     * practice anyway: [buildNotification] (and therefore this function)
     * is only ever called for a non-terminal download — the UIDT-required
     * first notification in `DownloadUidtJobService.onStartJob`, or
     * `emitCurrentState`'s refresh hook, which is gated on `status` not
     * being `"complete"`/`"failed"` — so there is no COMPLETE/
     * PERMANENT_FAILURE case to guard against here.
     *
     * Icons are plain stock system drawables — a notification action icon
     * is required by the API but not prominently displayed, so this
     * doesn't reach for custom art.
     */
    private fun actionsFor(downloadId: Long, paused: Boolean): List<android.app.Notification.Action> {
        val actions = mutableListOf<android.app.Notification.Action>()
        actions.add(
            if (paused) {
                notificationAction(
                    android.R.drawable.ic_media_play,
                    "Resume",
                    DownloadActionReceiver.resumePendingIntent(appContext, downloadId),
                )
            } else {
                notificationAction(
                    android.R.drawable.ic_media_pause,
                    "Pause",
                    DownloadActionReceiver.pausePendingIntent(appContext, downloadId),
                )
            },
        )
        actions.add(
            notificationAction(
                android.R.drawable.ic_menu_close_clear_cancel,
                "Cancel",
                DownloadActionReceiver.cancelPendingIntent(appContext, downloadId),
            ),
        )
        return actions
    }

    private fun notificationAction(
        iconResId: Int,
        label: CharSequence,
        pendingIntent: android.app.PendingIntent,
    ): android.app.Notification.Action =
        android.app.Notification.Action.Builder(
            android.graphics.drawable.Icon.createWithResource(appContext, iconResId),
            label,
            pendingIntent,
        ).build()

    /** Content text for a live (non-paused) download: bytes-downloaded/
     * total, plus speed and/or a remaining-time estimate once those are
     * available, falling back sensibly when total/speed aren't known yet
     * (e.g. before the response headers arrive). */
    private fun runningContentText(bytesDownloaded: Long, totalBytes: Long, bytesPerSecond: Double): String {
        val sizePart = if (totalBytes > 0) {
            "${formatByteSize(bytesDownloaded)} of ${formatByteSize(totalBytes)}"
        } else {
            "${formatByteSize(bytesDownloaded)} downloaded"
        }
        val speedPart = if (bytesPerSecond > 0) "${formatByteSize(bytesPerSecond.toLong())}/s" else null
        val remainingBytes = if (totalBytes > 0) totalBytes - bytesDownloaded else 0L
        val etaPart = formatRemainingTime(remainingBytes, bytesPerSecond)?.let { "$it left" }
        return listOfNotNull(sizePart, speedPart, etaPart).joinToString(" · ")
    }

    /** Content text for a paused download: no speed/ETA (nothing is
     * transferring), just how much is on disk so far. */
    private fun pausedContentText(bytesDownloaded: Long, totalBytes: Long): String {
        val sizePart = if (totalBytes > 0) {
            "${formatByteSize(bytesDownloaded)} of ${formatByteSize(totalBytes)}"
        } else {
            "${formatByteSize(bytesDownloaded)} downloaded"
        }
        return "Paused · $sizePart"
    }

    /**
     * Backstop dismissal for a notification whose job may never "end" on
     * its own -- and, since `DownloadUidtJobService.onStartJob` now uses
     * `JOB_END_NOTIFICATION_POLICY_DETACH` (this task), the ONLY thing
     * that ever removes a live download's notification at all. `DETACH`
     * means the job ending (however it ends) never touches the
     * notification, so this call is no longer a backstop for a handful of
     * edge cases layered on top of the system's own cleanup — it is the
     * WHOLE cleanup mechanism, and every genuine terminal transition
     * (complete, permanently failed, cancelled/removed) MUST call it, or
     * that download's notification is stuck forever.
     *
     * Terminal-point audit (every `cancelNotification` call site in this
     * file, confirmed correct as of the DETACH switch):
     *  - [cancelDownload] -- the user-facing cancel/remove verb (`removeDownload`
     *    is an alias for it). Always terminal by definition; calls it
     *    unconditionally and idempotently for both the "job was running" and
     *    "job was only scheduled, never started" cases (whole-branch review
     *    finding I4).
     *  - `runJob`'s `metadata == null` branch -- the job was dispatched for a
     *    download that was cancelled/removed/completed in the gap between
     *    scheduling and dispatch. No transfer ever starts, so this is the
     *    ONLY place that would otherwise clean up its (already-attached, via
     *    `setNotification`) notification.
     *  - The invalid-URL/-header branch of `runAttempt` and the terminal
     *    (4xx) branch of `handleResponseInner` -- both set
     *    `TransferPhase.PERMANENT_FAILURE`, which is terminal by definition
     *    (`Classification.classify` maps it to `"failed"` unconditionally,
     *    even if `paused` happens to still be true).
     *  - `handleResponseInner`'s success path, right after `markComplete`
     *    succeeds -- `TransferPhase.COMPLETE`, terminal by definition.
     *  - `init()`'s completed-info re-seed loop and `reconcileOnBoot`'s
     *    on-disk-promotion loop (both added by this task, defensively) --
     *    these re-derive an already-terminal state at boot rather than
     *    reacting to a live transition, for the narrow crash windows
     *    described at each call site. Idempotent, so harmless even in the
     *    overwhelmingly common case where the notification is already gone.
     *
     * And the converse, confirmed NOT to call it (all genuinely non-terminal):
     * `pauseDownload` (pausing must keep the notification up, showing
     * "Paused"), `unpauseDownload`, `forceResume`, `forceRestart`,
     * `abortAttempt` (a system-initiated pause-like stop that preserves
     * progress and leaves the job resumable), and the pre-attempt
     * blocked/retrying branches inside `runJob`.
     *
     * Cheap and idempotent (a no-op if nothing is currently posted under
     * `downloadId`), so it is always safe to call defensively, including
     * from boot-time reconciliation paths that are re-deriving a terminal
     * state rather than reacting to one happening live.
     */
    fun cancelNotification(downloadId: Long) {
        val manager = appContext.getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
        manager.cancel(downloadId.toInt())
    }

    private fun stateFor(downloadId: Long): DownloadState =
        states.computeIfAbsent(downloadId) { DownloadState() }

    /**
     * Starts (or re-joins) a download of `url` into `relativePath`.
     *
     * If a still-live download already targets that same file, this does NOT
     * start a second one — see [registerDownload] for why that would corrupt
     * the file, and for the same-URL/different-URL split. A double-tap that
     * fires this twice for the same model therefore gets the SAME downloadId
     * back both times, and the caller's event stream is unaffected.
     *
     * KNOWN GAP: on that idempotent same-url path the rest of the arguments
     * are IGNORED — the live download keeps the `allowMetered`, `headers`,
     * `title` and `description` it was created with. So "retry, this time
     * allowing metered" implemented as a second `startDownload` call still
     * does nothing. Route that through [forceResume] instead, which is the
     * one update-a-live-request verb this engine has: it flips the persisted
     * `allowMetered` for a download that is currently blocked on metered
     * data, and resumes rather than discarding progress. There is
     * deliberately no general "update this live request" verb beyond that.
     *
     * @throws IllegalArgumentException if `relativePath` escapes the
     *   downloads root, or if a live download already owns that path for a
     *   DIFFERENT url.
     */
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
        val metadata = DownloadRequestMetadata(url, relativePath, headers, allowMetered, title, description)
        val (id, isNew) = registerDownload(metadata)
        if (isNew) {
            // Whole-branch review finding I2: JobScheduler can REFUSE a UIDT
            // job (it returns RESULT_FAILURE rather than throwing — e.g.
            // scheduled outside the app's visible/foreground window).
            // Discarding that result used to leave a persisted requestStore
            // entry with no job behind it: `registerDownload` then reads that
            // entry as a LIVE owner of the path forever, so every later
            // startDownload for the same file silently returns this dead id
            // and schedules nothing. Roll the registration back instead, and
            // fail loudly — DownloadEngineBindService turns the exception
            // into an EVT_COMMAND_ERROR reply, which surfaces as a rejected
            // invoke in the UI.
            if (!UidtScheduler.scheduleJob(appContext, id, allowMetered)) {
                synchronized(startLock) {
                    requestStore.remove(id)
                    states.remove(id)
                }
                throw IllegalStateException(
                    "the system refused to schedule a download job right now; try again from the foreground",
                )
            }
        } else {
            Log.i(TAG, "startDownload: '$relativePath' is already being downloaded as $id; returning it instead of starting a duplicate")
        }
        // Emitted outside registerDownload's lock: listeners are foreign
        // code (a Messenger relay to the main process, in Task 5) and must
        // never run while this engine holds a lock.
        emitCurrentState(id)
        return id
    }

    /**
     * Allocates an id and persists the request for a genuinely new download,
     * or identifies the live one that already owns the same final file.
     * Returns `(downloadId, isNew)`.
     *
     * The attempt slot in [DownloadState] guarantees only that two attempts
     * of the SAME downloadId can't run at once. Two DIFFERENT downloadIds
     * pointed at the same `relativePath` each hold their own perfectly valid
     * slot, and would append to the same temp file and race the same final
     * `renameTo(dest)` -- straightforward corruption, and reachable from a
     * plain double-tap that fires two startDownload calls for one model. So
     * per-FILE exclusivity is enforced here, at the only point a new
     * downloadId is ever created.
     *
     * "Live" means a download that could still write to that file: queued,
     * running, retrying, or blocked. Two kinds of owner are deliberately NOT
     * live, because both are terminal and neither will ever touch the file
     * again without an explicit new request:
     *  * COMPLETE -- its `requestStore` entry is removed on completion, so it
     *    never even reaches this scan. Re-downloading over an already-finished
     *    file (the model-update case `LocalModelSection.tsx` describes) works
     *    exactly as before.
     *  * PERMANENT_FAILURE -- a 4xx or an invalid URL/header. Unlike COMPLETE
     *    this one KEEPS its `requestStore` entry, so without an explicit
     *    exclusion it would look live forever: retrying the same url would
     *    silently no-op (this returns the existing id, and `startDownload`
     *    then skips scheduling a job because it believes one is pending), and
     *    retrying a corrected url would throw -- exactly the model-update case
     *    above, denied for no reason.
     *
     * An owner with an attempt still in flight counts as live regardless of
     * phase: a terminal phase is written before the callback finishes
     * unwinding, and taking over the file in that window is not worth the
     * reasoning.
     *
     * Superseding a permanently-failed owner PRUNES it (entry, in-memory
     * state, and stale temp file) rather than leaving it beside the new
     * download. It is terminal and the user has just re-issued it, so keeping
     * it would show two entries for one file in `listDownloads()`, and -- the
     * real hazard -- it would still be `forceResume`-able, which would put two
     * live downloads on one path and reintroduce exactly the corruption this
     * whole guard exists to prevent. The prune is silent (no event): the
     * pruned id simply stops appearing in `listDownloads()`, the same way a
     * cancelled download does, and the new download's own event describes
     * what is now happening to that file.
     *
     * Same url -> hand back the existing id: a double-tap is idempotent, and
     * the caller gets the live download's events. Different url -> throw,
     * rather than silently ignoring the new url (which would leave the caller
     * believing it had queued a download of something it hadn't) or
     * clobbering the in-flight one. The caller must cancel first, which it
     * can do without guessing, since the exception names the owning id.
     *
     * Whole check-and-register under one lock so two concurrent calls (a
     * double-tap arriving on two IPC threads) cannot both pass the check.
     */
    private fun registerDownload(metadata: DownloadRequestMetadata): Pair<Long, Boolean> =
        synchronized(startLock) {
            val owners = downloadsTargeting(metadata.relativePath)
            val live = owners.firstOrNull { (id, _) -> !isTerminalOwner(id) }
            if (live != null) {
                val (existingId, existingMetadata) = live
                if (existingMetadata.url != metadata.url) {
                    throw IllegalArgumentException(
                        "relativePath '${metadata.relativePath}' is already owned by live download " +
                            "$existingId, which is fetching a different url; cancel or remove that " +
                            "download before starting this one",
                    )
                }
                return@synchronized existingId to false
            }
            // Nothing live owns this file. Anything still listed here is a
            // permanently-failed owner being superseded -- drop it.
            for ((staleId, staleMetadata) in owners) {
                Log.i(TAG, "startDownload: superseding permanently-failed download $staleId, which owned '${metadata.relativePath}'")
                requestStore.remove(staleId)
                states.remove(staleId)
                val staleTemp = tempFile(staleMetadata.relativePath)
                if (staleTemp.exists() && !staleTemp.delete()) {
                    Log.w(TAG, "startDownload: could not delete superseded download $staleId's temp file")
                }
            }
            val id = nextId.getAndIncrement()
            requestStore.put(id, metadata)
            stateFor(id).setPhase(TransferPhase.NOT_ATTEMPTED)
            id to true
        }

    /** Whether `downloadId` has reached a terminal phase and has no attempt
     * still unwinding -- i.e. it can no longer write to its file on its own,
     * so it does not block a new download of that path. See [registerDownload].
     * (COMPLETE is included for completeness; a completed download has no
     * `requestStore` entry, so it never reaches this check in practice.) */
    private fun isTerminalOwner(downloadId: Long): Boolean {
        val state = states[downloadId] ?: return false
        if (state.hasAttemptInFlight) return false
        return state.terminated ||
            state.phase == TransferPhase.COMPLETE ||
            state.phase == TransferPhase.PERMANENT_FAILURE
    }

    /** Every persisted download targeting the same final file as
     * `relativePath` -- see [registerDownload]. Compared by CANONICAL final
     * path, matching the orphan sweep's precedent, so two different but
     * equally valid spellings of one path (`models/x.gguf` vs
     * `./models/x.gguf`) are recognized as the same file. */
    private fun downloadsTargeting(relativePath: String): List<Pair<Long, DownloadRequestMetadata>> {
        val targetCanonical = canonicalFinalPathOrNull(relativePath)
        val matches = mutableListOf<Pair<Long, DownloadRequestMetadata>>()
        for (id in requestStore.allIds()) {
            val metadata = requestStore.get(id) ?: continue
            val existingCanonical = canonicalFinalPathOrNull(metadata.relativePath)
            val sameFile = if (targetCanonical != null && existingCanonical != null) {
                targetCanonical == existingCanonical
            } else {
                // Canonicalization failed for one of the two (an I/O error
                // under the app-private downloads root). Fall back to the
                // raw relativePath, which still catches the case this guard
                // exists for: the same caller asking for the same path twice.
                Log.w(TAG, "Could not canonicalize a path while checking download $id as a duplicate of '$relativePath'; falling back to a raw relativePath comparison")
                metadata.relativePath == relativePath
            }
            if (sameFile) matches.add(id to metadata)
        }
        return matches
    }

    private fun canonicalFinalPathOrNull(relativePath: String): String? = try {
        finalFile(relativePath).canonicalPath
    } catch (e: IOException) {
        null
    }

    /** True resume: does NOT touch persisted bytesDownloaded/validator —
     * the next attempt reads them as-is from requestStore and sends
     * Range/If-Range per RangeResume.kt.
     *
     * THE ONE EXCEPTION, and the reason this whole feature exists
     * (whole-branch review finding C3): if the download is CURRENTLY
     * classified `blocked_metered`, this flips its persisted `allowMetered`
     * to true before scheduling. `forceResume` is reached from exactly one
     * place in the UI for a blocked_metered row — the "Download over
     * cellular data anyway" button — and `runJob` re-reads
     * `metadata.allowMetered` fresh before EVERY attempt, so without this
     * the rescheduled job re-hits the identical pre-attempt check, re-reports
     * `blocked_metered`, and the button is a no-op. (This restores what
     * PR #104's DownloadManager-based forceResume did by cancelling and
     * re-creating the request with allowMetered=true; the UIDT engine can
     * simply update the persisted flag in place.)
     *
     * The flip is deliberately NARROW — it happens only when the block
     * reason is specifically metered. For any other classification
     * (`retrying`, `blocked_no_network`, `queued`, ...) forceResume is a
     * plain resume and the persisted flag is left exactly as the user set it
     * when they started the download.
     *
     * The actual "make a job happen" part — no-op if an attempt is already
     * in flight, else requeue and schedule, throwing if JobScheduler refuses
     * — is the shared [reschedule] helper; see its doc for that behavior and
     * the `@throws`. (Note that an in-flight attempt classifies as `running`,
     * so the metered flip above can never race one: it only fires for a
     * download that is not transferring.)
     */
    fun forceResume(downloadId: Long): Long? {
        val metadata = requestStore.get(downloadId) ?: return null
        // A download that happens to be paused when this is called (an
        // independent entry point Task 1 didn't originally coordinate with
        // `pauseDownload`/`unpauseDownload`) must have `paused` cleared here
        // too -- otherwise `reschedule` below would go on to actually
        // schedule a job while `paused` stayed durably true, an inconsistent
        // state `classify()` would keep reporting as "paused" even though a
        // job is genuinely running.
        if (metadata.paused) requestStore.updatePaused(downloadId, false)
        val state = stateFor(downloadId)
        var allowMetered = metadata.allowMetered
        // `paused` is hardcoded false here (not `metadata.paused`): by this
        // point it has just been cleared above if it was ever true, so
        // `metadata`'s now-stale captured value must not be reused for this
        // classification check.
        if (!allowMetered &&
            classify(state.phase, false, currentMeteredAvailability(), false) == "blocked_metered"
        ) {
            Log.i(TAG, "forceResume($downloadId): download is blocked on metered data; enabling metered for it")
            requestStore.updateAllowMetered(downloadId, true)
            allowMetered = true
        }
        return reschedule(downloadId, state, allowMetered, "forceResume")
    }

    /**
     * Shared tail of [forceResume] and [unpauseDownload]: if no attempt is
     * already in flight, resets the phase and asks `UidtScheduler` to
     * schedule a job for it, throwing on refusal so the caller sees the
     * failure rather than a silent no-op; either way, re-emits current
     * state.
     *
     * Deliberately does NOT touch `requestStore`'s `allowMetered` or
     * `paused` fields — those are each caller's own business (the metered
     * flip is exclusive to [forceResume]; clearing `paused` is exclusive to
     * [unpauseDownload]) so this helper only ever does the "make a job
     * happen" part common to both.
     *
     * If an attempt is ALREADY in flight for this download, this is a
     * deliberate no-op (beyond re-emitting current state): the download is
     * by definition already resuming, and scheduling another job for it
     * would only produce a dispatch that `runJob` has to decline.
     *
     * @throws IllegalStateException if JobScheduler refuses the job (see
     *   [UidtScheduler.scheduleJob]) — reported to the caller rather than
     *   silently returning a success this function did not achieve.
     */
    private fun reschedule(downloadId: Long, state: DownloadState, allowMetered: Boolean, caller: String): Long {
        if (!state.requeueIfIdle()) {
            Log.i(TAG, "$caller($downloadId): an attempt is already in flight; nothing to do")
            emitCurrentState(downloadId)
            return downloadId
        }
        if (!UidtScheduler.scheduleJob(appContext, downloadId, allowMetered)) {
            emitCurrentState(downloadId)
            throw IllegalStateException(
                "the system refused to schedule a download job right now; try again from the foreground",
            )
        }
        emitCurrentState(downloadId)
        return downloadId
    }

    /** Discards resume state and the partial temp file, then re-attempts
     * from byte 0 — the data-loss-warning path (see LocalModelSection.tsx
     * Task 8 for the UI-side warning).
     *
     * Unlike [forceResume] this does NOT touch `allowMetered`: "restart from
     * scratch" carries no statement about which networks the user is willing
     * to spend, so the flag stays exactly as they set it.
     *
     * @throws IllegalStateException if JobScheduler refuses the job. Note
     *   that by then the partial file and resume state are already gone
     *   (that is what the caller asked for) — the download stays live and
     *   restartable, it just isn't running yet.
     */
    fun forceRestart(downloadId: Long): Long? {
        val original = requestStore.get(downloadId) ?: return null
        val state = stateFor(downloadId)
        // If an attempt is currently streaming into the temp file we're
        // about to delete, stop it first -- otherwise the in-flight write
        // loop keeps writing to a now-unlinked file and, worse, its
        // eventual failure/rename path fires a spurious event for a
        // download the caller just explicitly restarted out from under.
        // CANCEL (not ABORT): this is a destructive reset, so the stopped
        // attempt must NOT persist progress on its way out. That reason is
        // recorded on the ATTEMPT, so it stays a CANCEL for that attempt's
        // whole remaining life -- a later supersession by the redispatched
        // attempt cannot re-interpret it as progress-preserving.
        state.stopCurrentAttempt(StopReason.CANCEL)
        tempFile(original.relativePath).delete()
        // paused = false: this is an independent entry point that Task 1
        // didn't originally coordinate with pauseDownload/unpauseDownload --
        // without clearing it here too, a restart of a paused download would
        // go on to actually schedule a job below while `paused` stayed
        // durably true, an inconsistent state classify() would keep
        // reporting as "paused" even though a job is genuinely running.
        requestStore.put(downloadId, original.copy(bytesDownloaded = 0, validator = null, paused = false))
        state.setPhase(TransferPhase.NOT_ATTEMPTED)
        if (!UidtScheduler.scheduleJob(appContext, downloadId, original.allowMetered)) {
            emitCurrentState(downloadId)
            throw IllegalStateException(
                "the system refused to schedule a download job right now; try again from the foreground",
            )
        }
        emitCurrentState(downloadId)
        return downloadId
    }

    fun cancelDownload(downloadId: Long) {
        // terminate() is permanent and is checked by every callback
        // checkpoint (see DownloadState.stopActionFor) as well as by the
        // completion path (markComplete), so an attempt that is mid-stream
        // right now can neither persist progress nor rename its temp file
        // into place after this point.
        val state = states[downloadId]
        state?.terminate()
        requestStore.get(downloadId)?.let { tempFile(it.relativePath).delete() }
        requestStore.remove(downloadId)
        // A COMPLETED download has no requestStore entry (removed on
        // completion) -- its file lives at the path recorded in the state's
        // `completed` record instead. Without this, removeDownload on a
        // finished download left the file on disk while dropping the record
        // entirely (a real regression vs. the old DownloadManager-based
        // code, which explicitly deleted the final file for a
        // STATUS_SUCCESSFUL row). Read AFTER terminate() so a completion
        // that landed concurrently is still seen here; markComplete's own
        // terminated check covers the opposite ordering.
        val completed = state?.completed
        states.remove(downloadId)
        if (completed != null) {
            val file = File(completed.absolutePath)
            if (file.exists() && !file.delete()) {
                Log.w(TAG, "Download $downloadId: failed to delete completed file at ${completed.absolutePath} during removeDownload")
            }
            persistCompletedInfo()
        }
        UidtScheduler.cancelJob(appContext, downloadId)
        // Whole-branch review finding I4. Cancelling the JOB is what makes a
        // RUNNING download's JOB_END_NOTIFICATION_POLICY_REMOVE notification
        // disappear — but a download cancelled while its job was only
        // SCHEDULED never started a job at all, so no job ever "ends" and
        // nothing would remove its notification if one were somehow up.
        // Belt-and-braces (and idempotent) for both cases, plus any
        // notification stranded by a previous :downloader process whose job
        // was killed rather than ended.
        cancelNotification(downloadId)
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
     *
     * Releasing the socket is UNCONDITIONAL — it is not gated on the phase.
     * The phase demotion below is a compare-and-set specifically so a
     * download that just reached COMPLETE/PERMANENT_FAILURE doesn't get
     * dragged back to NOT_ATTEMPTED by a late abort; but if the phase has
     * drifted for any other reason, this must still cancel the call and
     * mark the attempt stopped, or the transfer would keep running (and
     * keep holding the socket) after the system told us to stop.
     */
    fun abortAttempt(downloadId: Long) {
        val state = states[downloadId] ?: return
        val hadAttempt = state.stopCurrentAttempt(StopReason.ABORT)
        // Only demote a phase that is STILL exactly RUNNING at the moment
        // of the swap. Anything else (a completion or permanent failure
        // that landed a moment ago, or a phase some other path already
        // moved) keeps what it has.
        if (state.compareAndSetPhase(TransferPhase.RUNNING, TransferPhase.NOT_ATTEMPTED)) {
            emitCurrentState(downloadId)
        } else if (hadAttempt) {
            Log.i(TAG, "abortAttempt($downloadId): cancelled the in-flight call; phase was ${state.phase}, left as-is")
        }
    }

    /**
     * User-initiated pause: stops the in-flight transfer WITHOUT discarding
     * resume state or the partial temp file — same "preserve bytes"
     * primitive as [abortAttempt] (`StopReason.ABORT`, then a RUNNING-only
     * compare-and-set demotion to NOT_ATTEMPTED) — but unlike `abortAttempt`
     * this is PERMANENT until an explicit [unpauseDownload]:
     *
     * - `abortAttempt` is SYSTEM-initiated, via `DownloadUidtJobService
     *   .onStopJob` reacting to a lost UIDT constraint (e.g. Wi-Fi drops).
     *   It leaves the UIDT job scheduled/pending, so the job auto-resumes
     *   the moment the constraint is satisfied again — that's the whole
     *   point of `blocked_metered`/`blocked_no_network` auto-recovering.
     * - `pauseDownload` is USER-initiated (the notification/in-app Pause
     *   button). It additionally cancels the UIDT job outright
     *   (`UidtScheduler.cancelJob`) — a cancelled job cannot be
     *   constraint-redispatched by JobScheduler, which is the actual
     *   mechanism that prevents auto-resume here — and persists `paused =
     *   true` so the state survives an app/device restart (`requestStore
     *   .updatePaused`, and `rescheduleLiveDownloads()`'s boot sweep skips
     *   it). Only [unpauseDownload] clears it.
     *
     * A no-op (mirroring `abortAttempt`) if the download isn't known to
     * in-memory state.
     */
    fun pauseDownload(downloadId: Long) {
        val state = states[downloadId] ?: return
        state.stopCurrentAttempt(StopReason.ABORT)
        state.compareAndSetPhase(TransferPhase.RUNNING, TransferPhase.NOT_ATTEMPTED)
        if (state.phase == TransferPhase.COMPLETE || state.phase == TransferPhase.PERMANENT_FAILURE) {
            // Raced to a terminal state before this call landed (the attempt
            // finished or permanently failed concurrently) -- pausing a
            // finished/permanently-failed download is meaningless, and MUST
            // NOT persist `paused`: PERMANENT_FAILURE does not survive a
            // :downloader process restart (it re-seeds as NOT_ATTEMPTED per
            // this file's own "HEADS-UP" doc comment), but a durable
            // `paused=true` WOULD -- silently reclassifying the re-seeded
            // download as "paused" instead of the correct "queued".
            return
        }
        UidtScheduler.cancelJob(appContext, downloadId)
        requestStore.updatePaused(downloadId, true)
        // Whole-branch review finding: the guard above and this persist are
        // NOT one atomic operation -- `handleResponseInner` runs on OkHttp's
        // own callback thread (not synchronized against this method beyond
        // DownloadState's individual @Synchronized accessors) and can land
        // its own terminal `state.setPhase(PERMANENT_FAILURE)` in the window
        // between the guard's read above and the persist just above this
        // comment. Left unchecked, that races a durable `paused=true` onto a
        // download that is actually PERMANENT_FAILURE -- exactly the harmful
        // combination the guard above exists to prevent, just reached a few
        // instructions later. Re-checking here narrows the window to "the
        // gap between the two reads" rather than closing it outright, and
        // rolls back if it was lost -- the same tradeoff already accepted by
        // `emitCurrentState`'s own `!state.terminated` re-check elsewhere in
        // this class. `cancelJob` above is safe to leave as-is either way:
        // cancelling an already-finished/never-(re)scheduled job is a
        // harmless no-op.
        if (state.phase == TransferPhase.COMPLETE || state.phase == TransferPhase.PERMANENT_FAILURE) {
            requestStore.updatePaused(downloadId, false)
            return
        }
        emitCurrentState(downloadId)
    }

    /**
     * User-initiated resume of a download paused via [pauseDownload]:
     * clears the persisted `paused` flag, then reschedules exactly like
     * [forceResume]'s tail (see [reschedule]) — EXCEPT it does not touch
     * `allowMetered` at all. Resuming from an explicit user pause carries no
     * statement about which networks the user is willing to spend for it;
     * that flag stays exactly as it was before the pause (unlike
     * `forceResume`'s blocked-metered flip, which exists specifically for
     * the "Download over cellular data anyway" button).
     *
     * @return the downloadId, or null if it isn't known to `requestStore`
     *   (mirrors [forceResume]'s null-handling).
     * @throws IllegalStateException if JobScheduler refuses the job — see
     *   [reschedule].
     */
    fun unpauseDownload(downloadId: Long): Long? {
        val metadata = requestStore.get(downloadId) ?: return null
        requestStore.updatePaused(downloadId, false)
        val state = stateFor(downloadId)
        return reschedule(downloadId, state, metadata.allowMetered, "unpauseDownload")
    }

    fun listDownloads(): List<DownloadEntrySnapshot> =
        (requestStore.allIds() + states.keys).distinct().mapNotNull { id ->
            val state = states[id]
            val phase = state?.phase ?: TransferPhase.NOT_ATTEMPTED
            if (phase == TransferPhase.COMPLETE) {
                // Completion removes the requestStore entry (see
                // handleResponseInner), so a completed download is
                // reconstructed from the state's `completed` record instead
                // of requestStore -- otherwise it would vanish from this
                // list the instant it finished, breaking the bind/
                // snapshot reattachment path a later task depends on.
                val info = state?.completed
                val total = info?.bytes ?: state?.totalBytes ?: 0L
                return@mapNotNull DownloadEntrySnapshot(
                    downloadId = id,
                    status = "complete",
                    bytesDownloaded = total,
                    totalBytes = total,
                    absolutePath = info?.absolutePath,
                )
            }
            val metadata = requestStore.get(id) ?: return@mapNotNull null
            DownloadEntrySnapshot(
                downloadId = id,
                status = classify(phase, metadata.allowMetered, currentMeteredAvailability(), metadata.paused),
                bytesDownloaded = metadata.bytesDownloaded,
                totalBytes = state?.totalBytes ?: 0L,
                absolutePath = null,
            )
        }

    /** Called by `DownloadUidtJobService.onStartJob` — runs one attempt
     * (which may itself be a resume) and reports completion back via
     * `onDone` so the caller can call `jobFinished(params,
     * wantsReschedule = needsReschedule)`. `needsReschedule` is true iff
     * the attempt ended in a state where a later retry could plausibly
     * succeed (network hiccup, 5xx, timeout, or this dispatch declining
     * because another attempt is still unwinding) -- false for success,
     * deliberate cancellation, and permanent (4xx) failures. */
    fun runJob(downloadId: Long, onDone: (needsReschedule: Boolean) -> Unit) {
        // `jobFinished` must be called exactly once per dispatch, and the
        // error paths below can otherwise reach onDone twice (an exception
        // thrown by a path that had already reported). Collapse that to a
        // single call here rather than reasoning about it at every site.
        val reported = AtomicBoolean(false)
        val reportDone: (Boolean) -> Unit = { needsReschedule ->
            if (reported.compareAndSet(false, true)) {
                onDone(needsReschedule)
            } else {
                Log.w(TAG, "runJob($downloadId): onDone called more than once for one dispatch; ignoring the extra call")
            }
        }
        val metadata = requestStore.get(downloadId)
        if (metadata == null) {
            // Nothing left to download (cancelled/removed/completed between
            // the job being scheduled and dispatched). onStartJob has already
            // attached a notification to this job, and this dispatch is about
            // to end the job without ever transferring anything — the
            // JOB_END_NOTIFICATION_POLICY_REMOVE policy covers that, and this
            // is the same idempotent backstop cancelDownload uses (finding
            // I4).
            cancelNotification(downloadId)
            reportDone(false)
            return
        }
        val state = stateFor(downloadId)
        // The duplicate-attempt guard. This replaces the old
        // `phases[downloadId] == RUNNING` check, which every "reset the
        // phase and schedule a job" path (forceResume, forceRestart) walked
        // straight past. Acquiring the single attempt slot is atomic and
        // is the ONLY way to start a transfer, so no path can bypass it.
        val attempt = state.beginAttempt()
        if (attempt == null) {
            if (state.terminated) {
                Log.w(TAG, "runJob($downloadId) for a cancelled download; ignoring")
                reportDone(false)
                return
            }
            // An attempt is in flight. Two quite different cases:
            //  * phase RUNNING -- a genuinely duplicate dispatch (double
            //    forceResume, a JobScheduler re-dispatch) on a healthy
            //    transfer. Drop it: the running attempt will request its
            //    own reschedule if it fails, so asking for one here would
            //    just re-dispatch on every backoff for the whole transfer.
            //  * anything else (NOT_ATTEMPTED after a forceRestart or an
            //    abortAttempt) -- the previous attempt was stopped and is
            //    still unwinding, and nothing else will re-dispatch this
            //    download. Ask for a reschedule or it stalls.
            val healthyTransferInFlight = state.phase == TransferPhase.RUNNING
            Log.w(TAG, "runJob($downloadId) called while an attempt is already in flight (phase ${state.phase}); reschedule=${!healthyTransferInFlight}")
            reportDone(!healthyTransferInFlight)
            return
        }
        // From here on this dispatch OWNS the attempt slot, and every exit
        // path MUST release it via state.finishAttempt(attempt) -- including
        // an exceptional one. A slot left held is not a transient failure:
        // nothing else ever releases it, so every future dispatch for this
        // download would decline with "attempt already in flight" and the
        // download would be wedged for the life of the :downloader process.
        // The work below is not obviously throwing, but it is not
        // exception-free either: currentMeteredAvailability()'s
        // `getSystemService(...) as ConnectivityManager` is an unchecked
        // cast, and runAttempt's prologue touches the filesystem
        // (mkdirs/exists/length), where a SecurityException is not covered
        // by the IOException-only guard around the truncate.
        try {
            val availability = currentMeteredAvailability()
            if (availability == MeteredAvailability.NO_NETWORK ||
                (availability == MeteredAvailability.METERED_ONLY && !metadata.allowMetered)
            ) {
                // Pre-attempt check (design spec): don't waste a request.
                // Phase write BEFORE the slot release, matching every other
                // exit path: releasing first would let a dispatch that grabs
                // the just-freed slot reach setPhase(RUNNING) in the gap,
                // only for this thread's delayed NOT_ATTEMPTED write to
                // clobber it and misreport a running transfer as queued.
                state.setPhase(TransferPhase.NOT_ATTEMPTED)
                state.finishAttempt(attempt)
                emitCurrentState(downloadId)
                reportDone(true)
                return
            }
            state.setPhase(TransferPhase.RUNNING)
            emitCurrentState(downloadId)
            runAttempt(downloadId, metadata, state, attempt, reportDone)
        } catch (e: Exception) {
            Log.e(TAG, "Download $downloadId: attempt ${attempt.seq} failed to start", e)
            state.setPhase(TransferPhase.FAILED_ATTEMPT)
            state.finishAttempt(attempt)
            // Best-effort: emitting is itself one of the things that can
            // throw here, and the slot release above is what actually
            // matters.
            try {
                emitCurrentState(downloadId)
            } catch (emitError: Exception) {
                Log.e(TAG, "Download $downloadId: could not emit state after a failed attempt start", emitError)
            }
            // Retryable: this is an environment/transient failure, not a
            // property of the request, so let the scheduler try again
            // rather than leaving the download stuck.
            reportDone(true)
        }
    }

    private fun runAttempt(
        downloadId: Long,
        metadata: DownloadRequestMetadata,
        state: DownloadState,
        attempt: Attempt,
        onDone: (Boolean) -> Unit,
    ) {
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
            state.setPhase(TransferPhase.PERMANENT_FAILURE)
            state.finishAttempt(attempt)
            cancelNotification(downloadId)
            emitCurrentState(downloadId, reason = "INVALID_REQUEST")
            onDone(false)
            return
        }

        // Atomic hand-off: from here either the stop wins (we never touch
        // the network) or the call is visible to any later stop. The disk
        // work above happened while this attempt already held the slot, so
        // a stop during it is recorded on THIS attempt and observed here.
        if (!state.publishCall(attempt, call)) {
            Log.i(TAG, "Download $downloadId: attempt ${attempt.seq} was stopped before it reached the network")
            // A stop landing in the beginAttempt() -> setPhase(RUNNING)
            // window fails abortAttempt's CAS (the phase was still
            // NOT_ATTEMPTED at that instant) and runJob then writes RUNNING
            // *after* it, leaving the phase stuck at RUNNING with nothing in
            // flight -- self-healing on the next dispatch, but visibly wrong
            // until then. Undo it here, where we know for certain this
            // attempt never reached the network. A CAS rather than a plain
            // write so this can only ever undo OUR OWN RUNNING write (we
            // still hold the slot, so no later attempt can exist yet, but
            // the CAS makes that independent of that reasoning).
            val corrected = state.compareAndSetPhase(TransferPhase.RUNNING, TransferPhase.NOT_ATTEMPTED)
            state.finishAttempt(attempt)
            if (corrected) emitCurrentState(downloadId)
            onDone(false)
            return
        }

        try {
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) {
                    var needsReschedule = false
                    try {
                        if (state.stopActionFor(attempt) != null) {
                            // A deliberate stop (or a download cancelled
                            // outright). No response ever arrived, so this
                            // attempt wrote no bytes -- there is nothing to
                            // preserve and nothing to report; whoever
                            // requested the stop already set the state it
                            // wants.
                            Log.i(TAG, "Download $downloadId: attempt ${attempt.seq} stopped before a response")
                            return
                        }
                        Log.w(TAG, "Download $downloadId attempt ${attempt.seq} failed before a response", e)
                        state.setPhase(TransferPhase.FAILED_ATTEMPT)
                        emitCurrentState(downloadId)
                        needsReschedule = true
                    } finally {
                        state.finishAttempt(attempt)
                        onDone(needsReschedule)
                    }
                }

                override fun onResponse(call: Call, response: Response) {
                    var needsReschedule = false
                    try {
                        if (state.stopActionFor(attempt) != null) {
                            Log.i(TAG, "Download $downloadId: attempt ${attempt.seq} stopped before its body was read")
                            closeQuietly(response)
                            return
                        }
                        needsReschedule = handleResponse(
                            downloadId, metadata, response, requestedResume, temp, dest, state, attempt,
                        )
                    } finally {
                        // The attempt slot is released only HERE -- after
                        // the body has been fully streamed, not when the
                        // response headers arrive. That is what makes it
                        // impossible for a second attempt on this download
                        // to start while this one is still writing to the
                        // temp file.
                        state.finishAttempt(attempt)
                        onDone(needsReschedule)
                    }
                }
            })
        } catch (e: Exception) {
            // Defensive: enqueue() shouldn't throw for a freshly built
            // call, but the slot must not leak if it ever does.
            Log.e(TAG, "Download $downloadId: failed to enqueue attempt ${attempt.seq}", e)
            state.finishAttempt(attempt)
            onDone(true)
        }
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
        state: DownloadState,
        attempt: Attempt,
    ): Boolean = try {
        handleResponseInner(downloadId, metadata, response, requestedResume, temp, dest, state, attempt)
    } catch (e: Exception) {
        Log.e(TAG, "Unexpected error handling response for download $downloadId", e)
        closeQuietly(response)
        if (state.stopActionFor(attempt) != null) {
            // Stopped/cancelled/superseded: the exception is a consequence
            // of the stop, and this attempt has no right to write state.
            false
        } else {
            state.setPhase(TransferPhase.FAILED_ATTEMPT)
            emitCurrentState(downloadId)
            true
        }
    }

    private fun handleResponseInner(
        downloadId: Long,
        metadata: DownloadRequestMetadata,
        response: Response,
        requestedResume: Boolean,
        temp: File,
        dest: File,
        state: DownloadState,
        attempt: Attempt,
    ): Boolean {
        if (!response.isSuccessful) {
            response.close()
            val terminal = response.code in 400..499
            Log.w(TAG, "Download $downloadId got HTTP ${response.code}")
            state.setPhase(if (terminal) TransferPhase.PERMANENT_FAILURE else TransferPhase.FAILED_ATTEMPT)
            if (terminal) cancelNotification(downloadId)
            emitCurrentState(downloadId, reason = if (terminal) "HTTP_${response.code}" else null)
            return !terminal
        }
        val outcome = interpretResumeResponse(response.code, requestedResume)
        if (outcome == ResumeOutcome.FRESH_DOWNLOAD && temp.exists()) temp.delete()
        val body = response.body ?: run {
            Log.w(TAG, "Download $downloadId got a successful response with no body")
            state.setPhase(TransferPhase.FAILED_ATTEMPT)
            emitCurrentState(downloadId)
            return true
        }
        val validator = response.header("ETag") ?: response.header("Last-Modified")
        val base = if (outcome == ResumeOutcome.RESUMED) temp.length() else 0
        // `contentLength()` is -1 for a chunked / Content-Length-less
        // response, which made this `base - 1` — a garbage total that got
        // emitted straight to the UI's progress bar (whole-branch review
        // minor finding). The size-mismatch backstop below already guards on
        // `contentLength() >= 0`; give the reported total the same guard, and
        // report 0 = "unknown total" (the same convention `listDownloads`
        // and `emitCurrentState` already use for a download whose size isn't
        // known yet).
        val declaredLength = body.contentLength()
        val totalBytes = if (declaredLength >= 0) base + declaredLength else 0L
        state.totalBytes = totalBytes
        var written = if (outcome == ResumeOutcome.RESUMED) temp.length() else 0
        var lastPersistedAt = written
        // Fresh baseline for THIS attempt's speed samples -- see
        // DownloadState.resetSpeedSample's doc for why a resume after an
        // arbitrarily long idle gap must not compute its first rate across
        // that gap.
        state.resetSpeedSample(written, System.currentTimeMillis())
        val append = outcome == ResumeOutcome.RESUMED
        try {
            temp.sink(append = append).buffer().use { sink ->
                body.source().use { source ->
                    val buffer = okio.Buffer()
                    var read: Long
                    while (source.read(buffer, 65536).also { read = it } != -1L) {
                        // ONE stop checkpoint, checked every chunk. It
                        // covers, in one non-racy read (see
                        // DownloadState.stopActionFor):
                        //   * this attempt being explicitly stopped
                        //     (abortAttempt -> PRESERVE, cancelDownload/
                        //     forceRestart -> DISCARD), recorded on THIS
                        //     attempt so no other attempt's startup or
                        //     callback can consume or misread it;
                        //   * the whole download having been terminated;
                        //   * this attempt having been superseded.
                        // On supersession specifically: it cannot actually
                        // happen while this loop runs, because the attempt
                        // slot this loop holds is released only after
                        // handleResponse returns, and no attempt can start
                        // without it. The check stays as a cheap assertion
                        // of that invariant -- and it is a DISCARD, never a
                        // PRESERVE: a newer attempt would already have
                        // truncated the temp file to its own resume offset,
                        // so persisting this attempt's `written` would
                        // describe a file that no longer exists.
                        val stopAction = state.stopActionFor(attempt)
                        if (stopAction != null) {
                            if (stopAction == StopAction.PRESERVE) {
                                // Ordering note: this persist runs BEFORE
                                // the sink flushes -- the `use` block's
                                // close-and-flush happens as the non-local
                                // return below unwinds, just after. So up to
                                // one buffer's worth of `written` may not be
                                // on disk yet at this instant. Harmless, and
                                // deliberately not reordered: the resume path
                                // clamps with min(persisted, temp.length())
                                // and truncates to it, so a persisted value
                                // that briefly runs ahead of the file costs
                                // at most a re-fetch of that buffer, never
                                // correctness. (Contrast the exception path
                                // below, where the sink has ALREADY flushed
                                // by the time the catch runs.)
                                requestStore.updateProgress(downloadId, written, validator)
                            }
                            return false
                        }
                        sink.write(buffer, read)
                        written += read
                        if (written - lastPersistedAt >= PROGRESS_PERSIST_INTERVAL_BYTES) {
                            requestStore.updateProgress(downloadId, written, validator)
                            lastPersistedAt = written
                            // Same throttle as the progress persist above --
                            // see DownloadState.recordSpeedSample's doc.
                            state.recordSpeedSample(written, System.currentTimeMillis())
                            emitCurrentState(downloadId, bytesOverride = written, totalOverride = totalBytes)
                        }
                    }
                }
            }
        } catch (e: Exception) {
            // Same checkpoint: a cancelled socket surfaces here as an
            // IOException, and must be attributed to the stop that caused
            // it rather than reported as a transfer failure.
            val stopAction = state.stopActionFor(attempt)
            if (stopAction != null) {
                if (stopAction == StopAction.PRESERVE) {
                    // The exception comes from source.read() (the network
                    // side), so the sink's own close-and-flush on unwind
                    // still succeeded and `written` is safe to persist.
                    requestStore.updateProgress(downloadId, written, validator)
                }
                return false
            }
            Log.w(TAG, "Download $downloadId I/O error mid-transfer at byte $written", e)
            requestStore.updateProgress(downloadId, written, validator)
            state.setPhase(TransferPhase.FAILED_ATTEMPT)
            emitCurrentState(downloadId, bytesOverride = written, totalOverride = totalBytes)
            return true
        }
        // The body streamed to the end. A late ABORT is deliberately NOT
        // honored from here on: the bytes are all on disk, so finishing is
        // strictly better than throwing away a complete file (abortAttempt
        // exists to preserve progress, and completing preserves all of it).
        // A DISCARD is a different matter -- the user cancelled or restarted
        // this download, and renaming now would resurrect a file they asked
        // to be rid of.
        if (state.stopActionFor(attempt) == StopAction.DISCARD) {
            Log.i(TAG, "Download $downloadId: attempt ${attempt.seq} finished streaming but was cancelled; not completing it")
            return false
        }
        // Backstop for the resume-offset fix above: if the server told us
        // how many bytes to expect and what we actually wrote doesn't
        // match, don't rename over dest -- treat it as a failed (retryable)
        // attempt instead of silently reporting a truncated/corrupt file
        // as "complete".
        if (declaredLength >= 0 && written != totalBytes) {
            Log.w(TAG, "Download $downloadId size mismatch: wrote $written, expected $totalBytes")
            requestStore.updateProgress(downloadId, written, validator)
            state.setPhase(TransferPhase.FAILED_ATTEMPT)
            emitCurrentState(downloadId, reason = "SIZE_MISMATCH", bytesOverride = written, totalOverride = totalBytes)
            return true
        }
        requestStore.updateProgress(downloadId, written, validator)
        if (!temp.renameTo(dest)) {
            dest.delete()
            if (!temp.renameTo(dest)) {
                Log.e(TAG, "Download $downloadId failed to rename temp file to final destination")
                state.setPhase(TransferPhase.FAILED_ATTEMPT)
                emitCurrentState(downloadId)
                return true
            }
        }
        // Atomic against a cancelDownload that lands during the rename: if
        // the download was terminated in that window, undo the rename
        // rather than leave a file the user just asked to delete.
        if (!state.markComplete(CompletedRecord(dest.absolutePath, written))) {
            Log.i(TAG, "Download $downloadId was cancelled as it completed; deleting the file it had just finished")
            dest.delete()
            return false
        }
        cancelNotification(downloadId)
        // Synchronous (commit(), not apply()): this is the write Finding 6
        // is about -- durability across a process kill -- so it must be on
        // disk before this function returns, not queued for an async
        // write-behind that a kill immediately after could still lose.
        persistCompletedInfo(synchronous = true)
        emitCurrentState(downloadId, bytesOverride = written, totalOverride = written, absolutePathOverride = dest.absolutePath)
        requestStore.remove(downloadId)
        return false
    }

    private fun closeQuietly(response: Response) {
        try {
            response.close()
        } catch (e: Exception) {
            // Already closed or unclosable -- nothing more we can do.
        }
    }

    private fun emitCurrentState(
        downloadId: Long,
        reason: String? = null,
        bytesOverride: Long? = null,
        totalOverride: Long? = null,
        absolutePathOverride: String? = null,
    ) {
        val state = states[downloadId] ?: return
        val metadata = requestStore.get(downloadId)
        val status = classify(state.phase, metadata?.allowMetered ?: false, currentMeteredAvailability(), metadata?.paused ?: false)
        val snapshot = DownloadEventSnapshot(
            downloadId = downloadId,
            status = status,
            bytesDownloaded = bytesOverride ?: metadata?.bytesDownloaded ?: 0,
            totalBytes = totalOverride ?: state.totalBytes,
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
        // Notification refresh hook. This is deliberately the ONE place
        // that refreshes the live notification, rather than a call added
        // at every one of emitCurrentState's many call sites: every
        // trigger for a notification update (a byte-count-driven progress
        // tick, a status transition like running -> paused -> running, a
        // blocked/retrying transition, ...) already goes through
        // emitCurrentState, so putting the refresh here covers all of them
        // for free and keeps the "when do we refresh" decision in one
        // place. It naturally inherits emitCurrentState's own call-site
        // throttling too: the byte-count-driven path only calls this at
        // most once per PROGRESS_PERSIST_INTERVAL_BYTES (see
        // handleResponseInner), while every status-transition call site
        // calls it immediately/unthrottled -- exactly the "progress
        // throttled, transitions immediate" behavior the design calls for,
        // with no separate throttle needed here.
        //
        // Gated on `status` NOT being terminal ("complete"/"failed"):
        // every genuine terminal transition already calls
        // `cancelNotification(downloadId)` at (or immediately around) the
        // same `emitCurrentState` call that reports it (see e.g.
        // handleResponseInner's completion and PERMANENT_FAILURE paths).
        // Refreshing unconditionally here would resurrect the very
        // notification that sibling call just tore down -- the classic
        // "refresh right after cancel" stale-notification bug this gate
        // exists to prevent. For every non-terminal status this is safe to
        // call unconditionally: `NotificationManager.notify()` with the
        // same id either updates a notification that
        // `DownloadUidtJobService.onStartJob`'s `setNotification()` (or a
        // previous refresh) already posted, or posts a fresh one a beat
        // ahead of that -- e.g. right after `startDownload` schedules a
        // job for a brand-new download, before `onStartJob` has run yet.
        // That is harmless: `onStartJob` still unconditionally calls
        // `setNotification()` moments later regardless, so the UIDT
        // job-association requirement (see `cancelNotification`'s and
        // `buildNotification`'s own doc comments, whole-branch review
        // finding C2) is unaffected either way.
        // The `status != terminal` check above is a snapshot, not a lock --
        // it reflects `state.phase` at the moment THIS call computed
        // `status`, which is not synchronized against a concurrently-running
        // cancelDownload() on another thread. cancelDownload() calls
        // state.terminate() as its very first step, well before its own
        // cancelNotification() call further down, so re-checking
        // `state.terminated` here (as close to the notify() call as
        // possible) closes almost all of that window: a cancel that lands
        // between the status check above and this line now aborts the
        // refresh instead of racing cancelNotification()'s manager.cancel()
        // and potentially resurrecting a notification for a download that
        // no longer exists in either `states` or `requestStore`. This does
        // not fully eliminate the TOCTOU (no lock is taken), but collapses
        // the window to the handful of instructions between this check and
        // the notify() syscall, from what was previously the entire
        // listener-dispatch fan-out above (which can include a cross-process
        // Messenger relay).
        if (status != "complete" && status != "failed" && !state.terminated) {
            try {
                val manager = appContext.getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
                manager.notify(downloadId.toInt(), buildNotification(downloadId))
            } catch (e: Exception) {
                // Best-effort, same posture as the listener dispatch above:
                // a notification refresh failing must not take down the
                // transfer it's describing.
                Log.w(TAG, "Failed to refresh notification for download $downloadId", e)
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
     * Runs inside `init()`'s lock, before any job service can call in, so
     * there is no in-flight attempt to race here. Wrapped entirely in
     * try/catch by the caller (`init()`) -- this is best-effort startup
     * cleanup, not something that may crash engine initialization.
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
                val state = stateFor(id)
                state.setPhase(TransferPhase.COMPLETE)
                state.completed = CompletedRecord(dest.absolutePath, dest.length())
                state.totalBytes = dest.length()
                requestStore.remove(id)
                // Reaching this branch at all only requires the rename to
                // `dest` to have succeeded and `requestStore.remove()` to
                // have never run (that's `looksGenuinelyComplete`'s actual
                // precondition, above) -- a crash ANYWHERE in that window
                // reaches here, not just the narrow gap after
                // handleResponseInner's own cancelNotification() call for
                // that same completion. So this is NOT a no-op only for a
                // "single-line gap" -- it's a real, if uncommon, cleanup
                // path for the whole crash-during-completion window.
                // Cheap and idempotent either way (a no-op if the
                // notification is already gone). See this file's
                // terminal-point cancelNotification() audit for the full
                // reasoning.
                cancelNotification(id)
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

    /** Loads the persisted completed-download records, validating each
     * against disk: an entry whose file no longer exists (user cleared
     * it, an external delete, a `removeDownload` bug) must not resurrect
     * on every boot forever, since nothing else ever prunes it. Any
     * dropped entries are re-persisted immediately so the prune sticks. */
    private fun loadCompletedInfo(): Map<Long, CompletedRecord> {
        val raw = completedPrefs.getString(COMPLETED_KEY, null) ?: return emptyMap()
        val parsed = try {
            val obj = JSONObject(raw)
            val map = mutableMapOf<Long, CompletedRecord>()
            for (key in obj.keys()) {
                val entry = obj.getJSONObject(key)
                map[key.toLong()] = CompletedRecord(entry.getString("path"), entry.getLong("bytes"))
            }
            map
        } catch (e: Exception) {
            // Corrupt/unreadable persisted state -- start empty rather
            // than crash the engine (same posture as DownloadRequestStore's
            // own init block).
            Log.w(TAG, "Failed to parse persisted completed-download info; starting empty", e)
            return emptyMap()
        }
        val valid = parsed.filterValues { File(it.absolutePath).exists() }
        if (valid.size != parsed.size) {
            val staleIds = parsed.keys - valid.keys
            Log.w(TAG, "Dropping persisted completed-download entries whose file no longer exists on disk: $staleIds")
            writeCompletedInfo(valid, synchronous = false)
        }
        return valid
    }

    /** Persists every state's completion record. `synchronous = true` uses
     * `SharedPreferences.Editor.commit()` instead of `apply()` -- used ONLY
     * by the completion write in `handleResponseInner` (Finding 6's whole
     * point is durability across a process kill, and `apply()`'s async
     * write-behind could lose exactly that write to exactly the kind of
     * process kill this exists to survive). Every other caller (boot-time
     * reconcile promotions, cancel/remove pruning) stays on the default
     * async `apply()` -- consistent with the rest of this codebase's
     * posture (`DownloadRequestStore` also uses `apply()`); forcing every
     * write path synchronous isn't warranted for those. */
    private fun persistCompletedInfo(synchronous: Boolean = false) {
        val snapshot = mutableMapOf<Long, CompletedRecord>()
        for ((id, state) in states) {
            state.completed?.let { snapshot[id] = it }
        }
        writeCompletedInfo(snapshot, synchronous)
    }

    private fun writeCompletedInfo(map: Map<Long, CompletedRecord>, synchronous: Boolean) {
        val obj = JSONObject()
        for ((id, record) in map) {
            obj.put(
                id.toString(),
                JSONObject().apply {
                    put("path", record.absolutePath)
                    put("bytes", record.bytes)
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

    // --- Test seams (Task 4: NotificationContentTest, Robolectric) ---------
    //
    // `internal`, not `private`, for the same reason `DownloadState` itself is
    // `internal` rather than `private` -- see that class's doc comment: AGP
    // compiles the unit-test source set as a friend module, so `internal` is
    // visible from `src/test` and invisible to every actual consumer of this
    // plugin (the app module, at a different Gradle project boundary).
    //
    // `DownloadEngine` is a process-local singleton `object` (see this
    // object's own class doc), so a Robolectric test cannot get a fresh
    // instance per test the way `DownloadStateTest` constructs a fresh
    // `DownloadState()` per test -- every test method in the same Robolectric
    // sandbox shares this ONE object, and `requestStore`/`states` persist
    // across test methods within it. Rather than fighting that (resetting
    // shared singleton state between tests is fragile, and not even
    // representative of how the real singleton behaves), `NotificationContentTest`
    // gives each test its own downloadId, so tests cannot collide with each
    // other's entries -- exactly how two real, unrelated downloads coexist in
    // production. These two accessors are the seam that makes that possible
    // without going through `startDownload`'s full OkHttp/UidtScheduler flow,
    // which would require faking network and JobScheduler behavior that has
    // nothing to do with what `buildNotification` renders. Neither is called
    // from any production code path.
    internal fun requestStoreForTest(): DownloadRequestStore = requestStore
    internal fun stateForTest(downloadId: Long): DownloadState = stateFor(downloadId)
}
