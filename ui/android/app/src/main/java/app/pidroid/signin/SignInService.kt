package app.pidroid.signin

import android.app.ForegroundServiceStartNotAllowedException
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.util.Log
import app.pidroid.MainActivity

/**
 * A `shortService` foreground service that keeps the process alive while the user signs in in
 * the browser (C4). Rust owns the listener and the sign-in; this only holds the process. The
 * system calls [onTimeout] after about three minutes: the service stops, the listener stays.
 * Started by `HostChannel.openSignIn` from the visible activity, stopped by `endSignIn`.
 *
 * Main thread only. A stop that comes before `startForeground` is deferred ([stopRequested]):
 * stopping a service that was started as a foreground one and never went foreground crashes.
 */
class SignInService : Service() {
    companion object {
        private const val TAG = "Pidroid"
        const val CHANNEL = "sign-in"
        const val EXTRA_TITLE = "title"
        private const val NOTIFICATION_ID = 3

        private val state = SignInServiceState()
        private var instance: SignInService? = null
        private var stopRequested = false

        /** `startForegroundService` was called and `onStartCommand` has not run yet. */
        private var starting = false

        /** True from `startForeground` until the service stops. */
        val running: Boolean get() = state.running

        /** Starts the service for [title] (the provider's name); throws if the app may not start it. */
        fun start(ctx: Context, title: String) {
            stopRequested = false
            starting = true
            try {
                ctx.startForegroundService(Intent(ctx, SignInService::class.java).putExtra(EXTRA_TITLE, title.take(64)))
            } catch (e: RuntimeException) {
                starting = false
                throw e
            }
        }

        /** Stops the service (a no-op when it already stopped, e.g. on its timeout). */
        fun stop(ctx: Context) {
            val svc = instance
            if (svc == null) {
                // Not foreground yet: onStartCommand stops it right after startForeground.
                if (starting) stopRequested = true
                return
            }
            if (state.end() == SignInServiceState.Action.Stop) ctx.stopService(Intent(ctx, SignInService::class.java))
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        starting = false
        val title = intent?.getStringExtra(EXTRA_TITLE).orEmpty().ifBlank { "your provider" }
        val action = state.start(title) as SignInServiceState.Action.Foreground
        try {
            startForeground(
                NOTIFICATION_ID,
                notification(action.title),
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE,
            )
        } catch (e: ForegroundServiceStartNotAllowedException) {
            Log.w(TAG, "sign-in service not in the foreground: $e")
            state.end()
            stopSelf()
            return START_NOT_STICKY
        }
        instance = this
        if (stopRequested) {
            stopRequested = false
            state.end()
            stopSelf()
        }
        return START_NOT_STICKY
    }

    /** The system's time limit for a short service: stop, leave the listener to Rust (C4). */
    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.i(TAG, "sign-in service timed out")
        if (state.timeout() == SignInServiceState.Action.Stop) stopSelf()
    }

    override fun onDestroy() {
        if (instance === this) instance = null
        state.end()
        super.onDestroy()
    }

    private fun notification(title: String): Notification {
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Sign-in", NotificationManager.IMPORTANCE_LOW),
        )
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_popup_sync)
            .setContentTitle("Signing in to $title…")
            .setContentIntent(open)
            .setOngoing(true)
            .build()
    }
}
