package app.pidroid.lifecycle

import android.app.ForegroundServiceStartNotAllowedException
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import app.pidroid.MainActivity

/**
 * The `specialUse` foreground service that keeps the process alive while the agent works or
 * has work due within the grace window. It does no work itself: Rust's wake plan starts and
 * stops it ([Waker]). `START_NOT_STICKY`: recovery after a kill is the alarm's job.
 *
 * Start and stop run on the main thread, in order. A stop never calls `stopService` on a
 * service that has not called `startForeground` yet (the system would crash the app): the
 * service stops itself right after `startForeground` if a stop came in between.
 */
class AgentService : Service() {
    companion object {
        private const val TAG = "Pidroid"
        /** The `agent` channel: this service's notification and the awake cap's ([app.pidroid.notify.AwakeNotifier]). */
        const val CHANNEL = "agent"
        private const val NOTIFICATION_ID = 1
        private val main = Handler(Looper.getMainLooper())

        /** True from `startForeground` until [stop] (or `onDestroy`). */
        @Volatile
        var running: Boolean = false
            private set

        /** What the last plan asked for (main thread only). */
        private var wanted = false
        private var instance: AgentService? = null

        fun start(ctx: Context) = onMain {
            wanted = true
            if (running) return@onMain
            try {
                ctx.startForegroundService(Intent(ctx, AgentService::class.java))
            } catch (e: ForegroundServiceStartNotAllowedException) {
                // Outside an exemption (e.g. a plan applied from the background): the alarm
                // stays armed, and the next alarm starts the service.
                Log.w(TAG, "agent service not started: $e")
            }
        }

        /**
         * Stops the service. It counts as stopped at once, so a [start] right after (before
         * `onDestroy`) starts a new one instead of being dropped.
         */
        fun stop(ctx: Context) = onMain {
            wanted = false
            instance?.stopSelf()
            instance = null
            running = false
        }

        /** Creates the [CHANNEL] channel (a no-op once it exists). */
        fun createChannel(ctx: Context) {
            ctx.getSystemService(NotificationManager::class.java).createNotificationChannel(
                NotificationChannel(CHANNEL, "Agent activity", NotificationManager.IMPORTANCE_LOW),
            )
        }

        private fun onMain(block: () -> Unit) {
            if (Looper.myLooper() == Looper.getMainLooper()) block() else main.post(block)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        try {
            startForeground(NOTIFICATION_ID, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } catch (e: ForegroundServiceStartNotAllowedException) {
            Log.w(TAG, "agent service not in the foreground: $e")
            stopSelf()
            return START_NOT_STICKY
        }
        if (!wanted) {
            // A stop came in while this start was on its way.
            stopSelf()
            return START_NOT_STICKY
        }
        if (!running) Log.i(TAG, "agent service running")
        running = true
        instance = this
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        // A newer instance (started after a stop) keeps its state.
        if (instance === this) {
            instance = null
            running = false
        }
        Log.i(TAG, "agent service stopped")
        super.onDestroy()
    }

    private fun notification(): Notification {
        createChannel(this)
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_popup_sync)
            .setContentTitle("PiDroid agent is working")
            .setContentIntent(open)
            .setOngoing(true)
            .build()
    }
}
