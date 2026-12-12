package app.pidroid.lifecycle

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.util.Log

/**
 * Carries out the wake plan Rust computes (`waker.rs`, through `HostBridge.applyWake`): the
 * foreground service, one partial wakelock and one exact alarm. Kotlin decides nothing here.
 *
 * The alarm's time is kept in SharedPreferences `waker` (`alarmAtMs`, removed on cancel), so
 * `BOOT_COMPLETED` and `MY_PACKAGE_REPLACED` can arm it again ([rearmFromPrefs]).
 */
object Waker {
    private const val TAG = "Pidroid"
    private const val PREFS = "waker"
    private const val KEY_ALARM = "alarmAtMs"
    /** The one request code: there is only ever one alarm. */
    private const val REQUEST = 1
    private const val WAKELOCK_TAG = "pidroid:agent"

    private const val KEY_STREAK = "backstopStreak"

    private var wakeLock: PowerManager.WakeLock? = null

    /**
     * Unsettled boots in a row before this process's, once its first [backstop] counted its own
     * in [KEY_STREAK]; 0 after a plan was applied in this process.
     */
    private var earlierBoots: Int? = null

    /**
     * Carries out a plan; -1 is "none". [alarmAtMs] arms (or moves) the exact alarm, even
     * when unchanged; -1 cancels it. [wakelockMs] acquires (renews) the wakelock for that long;
     * -1 releases it. [service] starts or stops [AgentService].
     */
    @Synchronized
    fun apply(ctx: Context, service: Boolean, wakelockMs: Long, alarmAtMs: Long) {
        val app = ctx.applicationContext
        // Rust applies a plan only once the boot settled (or its resumed work runs): the boots
        // in a row that never settled end here. So a crash during resumed work (after a plan)
        // resets the streak and the next backstop is one heartbeat again; that loop is bounded
        // by Durable instead: its restartLimit (10) faults a task that keeps dying, and with no
        // task left to resume nothing re-arms the heartbeat.
        earlierBoots = 0
        if (prefs(app).getInt(KEY_STREAK, 0) != 0) prefs(app).edit().putInt(KEY_STREAK, 0).commit()
        try {
            if (alarmAtMs >= 0) arm(app, alarmAtMs) else cancel(app)
        } catch (e: RuntimeException) {
            // E.g. a SecurityException: the wakelock and the service still follow the plan.
            Log.e(TAG, "alarm $alarmAtMs not applied: $e")
        }
        val lock = lock(app)
        if (wakelockMs >= 0) {
            lock.acquire(wakelockMs)
        } else if (lock.isHeld) {
            lock.release()
        }
        if (service) AgentService.start(app) else AgentService.stop(app)
    }

    /**
     * The backstop while a boot is unsettled (Rust asks for [atMs], one heartbeat ahead): arms
     * the alarm unless one armed is due sooner and still ahead. Leaves the wakelock and the
     * service as they are. Boots that never settle back off: the first call of each process
     * counts one more in prefs `backstopStreak` (reset by the first plan [apply]d), and the
     * delay doubles per earlier unsettled boot in a row ([backstopDelayMs]), so a boot that
     * crashes every time wakes the device at most hourly, while one alarm stays armed.
     */
    @Synchronized
    fun backstop(ctx: Context, atMs: Long) {
        val app = ctx.applicationContext
        val now = System.currentTimeMillis()
        val earlier = earlierBoots ?: prefs(app).getInt(KEY_STREAK, 0).also {
            prefs(app).edit().putInt(KEY_STREAK, it + 1).commit()
            earlierBoots = it
        }
        val at = now + backstopDelayMs(atMs - now, earlier)
        val armed = armedAtMs(app)
        if (armed != null && armed > now && armed <= at) return
        try {
            arm(app, at)
        } catch (e: RuntimeException) {
            Log.e(TAG, "backstop alarm $at not armed: $e")
        }
    }

    /**
     * `BOOT_COMPLETED` or `MY_PACKAGE_REPLACED` (a reboot drops alarms, an update may): arms the stored
     * alarm again (one already past fires at once).
     */
    @Synchronized
    fun rearmFromPrefs(ctx: Context) {
        val app = ctx.applicationContext
        val at = prefs(app).getLong(KEY_ALARM, -1)
        if (at >= 0) {
            Log.i(TAG, "boot: re-arming the alarm for $at")
            arm(app, at)
        }
    }

    /**
     * The time (epoch ms) of the alarm this app armed last, or null when [isArmed] is false.
     * An alarm that already fired still counts as armed until the next plan replaces or
     * cancels it (its `PendingIntent` stays).
     */
    fun armedAtMs(ctx: Context): Long? {
        if (!isArmed(ctx)) return null
        return prefs(ctx.applicationContext).getLong(KEY_ALARM, -1).takeIf { it >= 0 }
    }

    /**
     * Whether the alarm's `PendingIntent` exists: armed and not cancelled since (cancel also
     * cancels the intent). It says nothing about whether AlarmManager still holds the alarm: a
     * reboot drops alarms but not the prefs ([rearmFromPrefs] arms them again), and a force
     * stop drops the alarms and the app's `PendingIntent`s alike, so after one this is false.
     */
    fun isArmed(ctx: Context): Boolean = pending(ctx.applicationContext, PendingIntent.FLAG_NO_CREATE) != null

    /**
     * The alarm fired and is about to start the service: holds the wakelock (unless held) for
     * at most [HEARTBEAT_MS], so the device does not sleep while the boot it starts is still
     * unsettled (Rust applies no plan, and so no wakelock, until then: `app.rs` module doc). The
     * first plan applied renews or releases it; if none comes, the cap releases it and the
     * backstop alarm fires again.
     */
    @Synchronized
    fun holdForAlarm(ctx: Context) {
        val lock = lock(ctx.applicationContext)
        if (!lock.isHeld) lock.acquire(HEARTBEAT_MS)
    }

    /** Whether the wakelock is held. */
    @Synchronized
    fun wakelockHeld(): Boolean = wakeLock?.isHeld == true

    private fun arm(app: Context, at: Long) {
        val pi = pending(app, 0)!!
        app.getSystemService(AlarmManager::class.java)
            .setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
        prefs(app).edit().putLong(KEY_ALARM, at).commit()
    }

    private fun cancel(app: Context) {
        pending(app, PendingIntent.FLAG_NO_CREATE)?.let {
            app.getSystemService(AlarmManager::class.java).cancel(it)
            it.cancel()
        }
        prefs(app).edit().remove(KEY_ALARM).commit()
    }

    private fun pending(app: Context, flags: Int): PendingIntent? {
        val intent = Intent(app, PlatformReceiver::class.java).setAction(PlatformReceiver.ACTION_ALARM)
        return PendingIntent.getBroadcast(
            app,
            REQUEST,
            intent,
            flags or PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }

    private fun lock(app: Context): PowerManager.WakeLock = wakeLock ?: app
        .getSystemService(PowerManager::class.java)
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKELOCK_TAG)
        .apply { setReferenceCounted(false) }
        .also { wakeLock = it }

    private fun prefs(app: Context) = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
}

/**
 * Rust's release `HEARTBEAT_MS` (`waker.rs`): the wakelock cap of an alarm-started boot
 * ([Waker.holdForAlarm]). The debug APK's heartbeat is shorter (`AppConfig::heartbeat_ms`); this cap
 * stays above it.
 */
const val HEARTBEAT_MS = 60_000L

/** The longest backstop delay: a boot that never settles wakes the device at most hourly. */
const val BACKSTOP_MAX_MS = 3_600_000L

/**
 * The backstop delay after [streak] earlier boots in a row that never settled: [baseMs] (one
 * heartbeat) doubled per boot, at most 6 times, capped at [BACKSTOP_MAX_MS].
 */
fun backstopDelayMs(baseMs: Long, streak: Int): Long =
    minOf(maxOf(baseMs, 0L) shl streak.coerceIn(0, 6), BACKSTOP_MAX_MS)
