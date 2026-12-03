package app.pidroid.debug

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder

/**
 * Debug build only: a short foreground service that keeps the self-test's process from being
 * frozen while a test waits with the UI detached. Without any foreground service or visible
 * activity the process is cached, and Android's cached-apps freezer stops it about 10 s later
 * (seen on the API 36 emulator, plan 2c Task 11): the test thread and the core's timers then
 * stop. It is not [app.pidroid.lifecycle.AgentService], so the service, wakelock and UI state a
 * test checks are untouched. Started while the test's activity is still visible.
 */
class SelfTestKeepAlive : Service() {
    companion object {
        private const val CHANNEL = "selftest"
        private const val NOTIFICATION_ID = 7301

        fun start(ctx: Context) {
            ctx.startForegroundService(Intent(ctx, SelfTestKeepAlive::class.java))
        }

        fun stop(ctx: Context) {
            ctx.stopService(Intent(ctx, SelfTestKeepAlive::class.java))
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Self-test", NotificationManager.IMPORTANCE_LOW))
        val n = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setContentTitle("Self-test running")
            .build()
        startForeground(NOTIFICATION_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE)
        return START_NOT_STICKY
    }

    /** A short service must stop by its timeout (about 3 minutes). */
    override fun onTimeout(startId: Int) {
        stopSelf()
    }
}
