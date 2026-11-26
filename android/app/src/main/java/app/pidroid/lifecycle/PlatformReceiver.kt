package app.pidroid.lifecycle

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import app.pidroid.core.Native

/**
 * The alarm ([ACTION_ALARM]) and `BOOT_COMPLETED`, nothing else. `Application.onCreate` has
 * already installed the core (and run the user-Stop check) when this runs.
 */
class PlatformReceiver : BroadcastReceiver() {
    companion object {
        const val ACTION_ALARM = "app.pidroid.ALARM"
        private const val TAG = "Pidroid"
    }

    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            ACTION_ALARM -> {
                if (UserStop.isPaused(context)) {
                    Log.i(TAG, "alarm: paused by a user Stop; nothing started")
                    return
                }
                Log.i(TAG, "alarm")
                // Inside the alarm's background-start window; Rust's plan stops the service
                // again if no work is due.
                AgentService.start(context)
                Native.alarm()
            }
            Intent.ACTION_BOOT_COMPLETED -> Waker.rearmFromPrefs(context)
        }
    }
}
