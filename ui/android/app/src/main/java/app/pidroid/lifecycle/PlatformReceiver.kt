package app.pidroid.lifecycle

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import app.pidroid.core.Core
import app.pidroid.core.Native

/**
 * The alarm ([ACTION_ALARM]), `BOOT_COMPLETED` and `MY_PACKAGE_REPLACED`, nothing else.
 * `Application.onCreate` has already tried to install the core (and run the user-Stop check)
 * when this runs.
 */
class PlatformReceiver : BroadcastReceiver() {
    companion object {
        const val ACTION_ALARM = "app.pidroid.ALARM"
        private const val TAG = "Pidroid"

        /**
         * The alarm fired. Without a core ([Core.ready] false: its key file could not be
         * opened) no plan would ever come, so everything is turned off here (no service, no
         * wakelock, no alarm) and the work waits until the user opens the app. Otherwise the
         * wakelock is held ([Waker.holdForAlarm]) and the service started for the boot or
         * resume the alarm starts; Rust's plan stops them again if no work is due.
         */
        fun onAlarm(context: Context, coreReady: Boolean = Core.ready) {
            if (UserStop.isPaused(context)) {
                Log.i(TAG, "alarm: paused by a user Stop; nothing started")
                return
            }
            if (!coreReady) {
                Log.w(TAG, "alarm: no core; turning the service, wakelock and alarm off")
                Waker.apply(context, false, -1, -1)
                return
            }
            Log.i(TAG, "alarm")
            // Inside the alarm's background-start window.
            Waker.holdForAlarm(context)
            AgentService.start(context)
            Native.alarm()
        }
    }

    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            ACTION_ALARM -> onAlarm(context)
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> Waker.rearmFromPrefs(context)
        }
    }
}
