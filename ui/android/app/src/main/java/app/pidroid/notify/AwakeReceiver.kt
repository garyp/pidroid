package app.pidroid.notify

import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import app.pidroid.core.Native

/**
 * The awake cap notification's **Keep going** ([AwakeNotifier]), reached only through its
 * explicit, immutable `PendingIntent` (not exported). As with [ApprovalReceiver], the action
 * requires authentication, and an action that arrives while the device is locked (a
 * notification listener firing the PendingIntent without the unlock prompt) is refused.
 * `Native.keepGoing` returns at once (the core resumes in the background).
 */
class AwakeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val locked = context.applicationContext.getSystemService(KeyguardManager::class.java).isDeviceLocked
        if (keepGoing(locked) { Native.keepGoing() }) {
            Log.i(TAG, "awake cap: Keep going from its notification")
        } else {
            Log.w(TAG, "awake cap: Keep going arrived while the device is locked; refused")
        }
    }

    companion object {
        private const val TAG = "Pidroid"

        /** Calls [keepGoing] unless the device was [locked]; returns whether it did. */
        fun keepGoing(locked: Boolean, keepGoing: () -> Unit): Boolean {
            if (locked) return false
            keepGoing()
            return true
        }
    }
}
