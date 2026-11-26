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
 * `BOOT_COMPLETED` can arm it again ([rearmFromPrefs]).
 */
object Waker {
    private const val TAG = "Pidroid"
    private const val PREFS = "waker"
    private const val KEY_ALARM = "alarmAtMs"
    /** The one request code: there is only ever one alarm. */
    private const val REQUEST = 1
    private const val WAKELOCK_TAG = "pidroid:agent"

    private var wakeLock: PowerManager.WakeLock? = null

    /**
     * Carries out a plan; -1 is "none". [alarmAtMs] arms (or moves) the exact alarm, even
     * when unchanged; -1 cancels it. [wakelockMs] acquires (renews) the wakelock for that long;
     * -1 releases it. [service] starts or stops [AgentService].
     */
    @Synchronized
    fun apply(ctx: Context, service: Boolean, wakelockMs: Long, alarmAtMs: Long) {
        val app = ctx.applicationContext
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
     * The backstop while a boot is unsettled: arms the alarm at [atMs] unless one armed is due
     * sooner and still ahead. Leaves the wakelock and the service as they are.
     */
    @Synchronized
    fun backstop(ctx: Context, atMs: Long) {
        val app = ctx.applicationContext
        val armed = armedAtMs(app)
        if (armed != null && armed > System.currentTimeMillis() && armed <= atMs) return
        try {
            arm(app, atMs)
        } catch (e: RuntimeException) {
            Log.e(TAG, "backstop alarm $atMs not armed: $e")
        }
    }

    /** `BOOT_COMPLETED`: arms the stored alarm again (one already past fires at once). */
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
     * cancels the intent). It says nothing about whether AlarmManager still holds the alarm
     * (a force stop drops alarms but not this answer).
     */
    fun isArmed(ctx: Context): Boolean = pending(ctx.applicationContext, PendingIntent.FLAG_NO_CREATE) != null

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
