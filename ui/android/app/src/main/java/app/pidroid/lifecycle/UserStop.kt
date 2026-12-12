package app.pidroid.lifecycle

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Process
import android.util.Log

/** One `ApplicationExitInfo`: its reason, when the process died (epoch ms), its description and process name. */
data class ExitRecord(
    val reason: Int,
    val timestampMs: Long,
    val description: String? = null,
    val processName: String? = null,
)

/**
 * The user-Stop check (spec §7.1). A user who stops the app (Task Manager "Stop" or force
 * stop) pauses the agent: the next process start boots nothing and arms nothing until the
 * user opens the app ([clear], called by `MainActivity.onResume`). Two signals, either one
 * pauses:
 * - the documented one: this process's `ApplicationStartInfo.wasForceStopped()` (API 35), "the
 *   first process launch for an app since it was force-stopped", whose alarms and jobs the
 *   system then cleared;
 * - the newest `ApplicationExitInfo` being `REASON_USER_REQUESTED` (but not a swipe from
 *   Recents), kept for a Stop that start record does not report.
 * The state lives in SharedPreferences `userstop`.
 */
object UserStop {
    private const val TAG = "Pidroid"
    private const val PREFS = "userstop"
    private const val KEY_PAUSED = "paused"
    private const val KEY_LAST_SEEN = "lastSeenMs"
    /** Exit records read (newest first): enough that the child processes a Stop also ends do not crowd out the app's own. */
    private const val MAX_RECORDS = 16
    /** Start records read to find this process's (newest first; it may still be in progress). */
    private const val MAX_START_RECORDS = 5
    /** `ApplicationExitInfo.description` of a swipe from Recents (`REASON_USER_REQUESTED`). */
    const val REMOVE_TASK = "remove task"

    /**
     * Pure: the paused state and the newest exit timestamp seen, from [records] (any order) and
     * [forceStopped] (this process's start record says the app was force-stopped). A force stop
     * pauses. Otherwise only the newest record counts, and only if it is newer than
     * [lastSeenMs]: then a user request pauses, any other reason keeps [pausedNow]. Pausing is
     * undone only by [clear]. A swipe from Recents is recorded as a user request with the
     * description [REMOVE_TASK]; it is not a Stop, so such records are ignored. With [mainProcess],
     * only that process's records count: a Stop also ends the child processes (the isolated
     * `:runtime` child's record, "isolated not needed", can be newer than the app's own), and a
     * child that exits on its own is not an app exit.
     */
    fun decide(
        records: List<ExitRecord>,
        lastSeenMs: Long,
        pausedNow: Boolean,
        forceStopped: Boolean = false,
        mainProcess: String? = null,
    ): Pair<Boolean, Long> {
        val now = pausedNow || forceStopped
        val newest = records
            .filter { mainProcess == null || it.processName == null || it.processName == mainProcess }
            .filter { it.description != REMOVE_TASK }
            .maxByOrNull { it.timestampMs }
        if (newest == null || newest.timestampMs <= lastSeenMs) return now to lastSeenMs
        val paused = now || newest.reason == ApplicationExitInfo.REASON_USER_REQUESTED
        return paused to newest.timestampMs
    }

    /**
     * Whether this process's start record (matched by pid) says the app was force-stopped. False
     * when Android cannot read its start records ([readOrNull]); the exit-record signal still
     * applies then.
     */
    fun startedAfterForceStop(ctx: Context): Boolean {
        val am = ctx.getSystemService(ActivityManager::class.java)
        val pid = Process.myPid()
        val stopped = readOrNull {
            am.getHistoricalProcessStartReasons(MAX_START_RECORDS)
                .firstOrNull { it.pid == pid }
                ?.wasForceStopped() == true
        }
        if (stopped == null) Log.w(TAG, "user stop: the start records could not be read")
        return stopped == true
    }

    /**
     * [read]'s answer, or null when it throws. Android 16 (API 36) has thrown
     * `BadParcelableException` while unmarshalling one of the app's own start records (run.cloud,
     * 2026-12-09); unguarded, that crashes the app at every start while the record is kept.
     */
    internal fun <T> readOrNull(read: () -> T): T? =
        try {
            read()
        } catch (e: RuntimeException) {
            null
        }

    /** At process start: reads the newest exit records and this process's start record, stores the decision and returns it. */
    fun checkAtStart(ctx: Context): Boolean {
        val am = ctx.getSystemService(ActivityManager::class.java)
        val records = am.getHistoricalProcessExitReasons(ctx.packageName, 0, MAX_RECORDS)
            .map { ExitRecord(it.reason, it.timestamp, it.description, it.processName) }
        val prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val (paused, seen) = decide(
            records,
            prefs.getLong(KEY_LAST_SEEN, 0),
            prefs.getBoolean(KEY_PAUSED, false),
            forceStopped = startedAfterForceStop(ctx),
            mainProcess = ctx.applicationInfo.processName,
        )
        prefs.edit().putBoolean(KEY_PAUSED, paused).putLong(KEY_LAST_SEEN, seen).commit()
        if (paused) Log.i(TAG, "user stop: the agent stays paused until the app is opened")
        return paused
    }

    /** Whether the agent is paused by a user Stop. */
    fun isPaused(ctx: Context): Boolean =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_PAUSED, false)

    /** The user opened the app: unpauses (the newest seen exit stays seen). */
    fun clear(ctx: Context) {
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(KEY_PAUSED, false).commit()
    }
}
