package app.pidroid

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.os.IBinder
import androidx.core.app.NotificationCompat

/**
 * AgentService — foreground Android Service that hosts the Pi agent worker.
 *
 * Phase 6 Task 5 (background sessions). This stub covers 5a: Service declaration +
 * foreground notification. The agent worker (5b) will be hosted inside a hidden
 * WebView attached to this service once the IPC bridge (5c/5d) is ready.
 *
 * Lifecycle:
 *  - Started by MainActivity via startForegroundService() when the app launches.
 *  - Promoted to foreground immediately in onStartCommand() — Android requires
 *    startForeground() within 5 seconds of startForegroundService().
 *  - The persistent notification keeps the OS from killing the process while the
 *    agent is running a long task and the user has backgrounded the app.
 *  - stopSelf() / stopService() called when the user explicitly quits the app.
 *
 * TODO(5b): Create a hidden WebView here and load agent-only.html.
 * TODO(5c): Route UI↔Agent messages through Tauri IPC (Rust mediates both WebViews).
 * TODO(5d): Expose a "get existing session" Rust command so the UI reconnects on resume.
 */
class AgentService : Service() {

    companion object {
        const val CHANNEL_ID = "pidroid_agent_channel"
        const val NOTIFICATION_ID = 1
        const val ACTION_START = "app.pidroid.action.START_AGENT"
        const val ACTION_STOP = "app.pidroid.action.STOP_AGENT"
    }

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
                return START_NOT_STICKY
            }
            else -> {
                // Start foreground immediately — Android kills us if we don't within 5 s
                startForeground(NOTIFICATION_ID, buildNotification())
            }
        }
        // START_STICKY: if the OS kills us, restart with null intent (re-promotes to fg)
        return START_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? {
        // Not a bound service — clients communicate via Tauri IPC, not direct binding
        return null
    }

    override fun onDestroy() {
        super.onDestroy()
        // TODO(5b): Tear down the hidden WebView here
    }

    // -------------------------------------------------------------------------
    // Notification helpers
    // -------------------------------------------------------------------------

    private fun createNotificationChannel() {
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Pi Agent",
            NotificationManager.IMPORTANCE_LOW,  // LOW = no sound, still shows in status bar
        ).apply {
            description = "Keeps the Pi coding agent running while you switch apps"
            setShowBadge(false)
        }
        val nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(channel)
    }

    private fun buildNotification(): Notification {
        // Tap the notification → bring MainActivity to the foreground
        val tapIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
        }
        val tapPendingIntent = PendingIntent.getActivity(
            this,
            0,
            tapIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("Pi agent")
            .setContentText("Running in background")
            .setSmallIcon(R.drawable.ic_agent_notification)
            .setContentIntent(tapPendingIntent)
            .setOngoing(true)          // persistent — user cannot dismiss
            .setSilent(true)           // no sound/vibration on update
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .build()
    }
}
