package app.pidroid.lifecycle

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.util.Log

/** One `ApplicationExitInfo`: its reason and when the process died (epoch ms). */
data class ExitRecord(val reason: Int, val timestampMs: Long)

/**
 * The user-Stop check (spec §7.1). A user who stops the app (Task Manager "Stop" or force
 * stop: `REASON_USER_REQUESTED`) pauses the agent: the next process start boots nothing and
 * arms nothing until the user opens the app ([clear], called by `MainActivity.onResume`).
 * The state lives in SharedPreferences `userstop`.
 */
object UserStop {
    private const val TAG = "Pidroid"
    private const val PREFS = "userstop"
    private const val KEY_PAUSED = "paused"
    private const val KEY_LAST_SEEN = "lastSeenMs"
    private const val MAX_RECORDS = 5

    /**
     * Pure: the paused state and the newest exit timestamp seen, from [records] (any order).
     * Only the newest record counts, and only if it is newer than [lastSeenMs]: then a user
     * request pauses, any other reason keeps [pausedNow]. Pausing is undone only by [clear].
     */
    fun decide(records: List<ExitRecord>, lastSeenMs: Long, pausedNow: Boolean): Pair<Boolean, Long> {
        val newest = records.maxByOrNull { it.timestampMs }
        if (newest == null || newest.timestampMs <= lastSeenMs) return pausedNow to lastSeenMs
        val paused = pausedNow || newest.reason == ApplicationExitInfo.REASON_USER_REQUESTED
        return paused to newest.timestampMs
    }

    /** At process start: reads the newest exit records, stores the decision and returns it. */
    fun checkAtStart(ctx: Context): Boolean {
        val am = ctx.getSystemService(ActivityManager::class.java)
        val records = am.getHistoricalProcessExitReasons(ctx.packageName, 0, MAX_RECORDS)
            .map { ExitRecord(it.reason, it.timestamp) }
        val prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val (paused, seen) = decide(
            records,
            prefs.getLong(KEY_LAST_SEEN, 0),
            prefs.getBoolean(KEY_PAUSED, false),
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
