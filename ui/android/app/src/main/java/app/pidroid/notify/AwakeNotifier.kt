package app.pidroid.notify

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.pidroid.MainActivity
import app.pidroid.core.Native
import app.pidroid.lifecycle.AgentService
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The awake cap (plan 2a Task 3): Rust pauses background work that stayed awake an hour with
 * no UI attached and calls [show] (`HostBridge.awakePaused`). The notification, on the
 * existing `agent` channel under its own tag (not the service's), says so and has one action,
 * **Keep going**: it requires the device unlocked (`setAuthenticationRequired`, as the approval
 * actions) and goes to the non-exported [AwakeReceiver] through an explicit, immutable
 * `PendingIntent`. A tap opens the app, which clears the pause too. Rust removes the
 * notification when the pause clears.
 *
 * "UI attached" is the app process being in the foreground ([register]: `ProcessLifecycleOwner`,
 * the signal [ApprovalNotifier] uses), reported through `Native.uiVisible`.
 */
object AwakeNotifier {
    const val NOTIFICATION_TAG = "awake-paused"
    const val NOTIFICATION_ID = 1
    const val TITLE = "PiDroid paused background work after an hour"
    const val KEEP_GOING = "Keep going"
    /** The content intent's request code: distinct from the agent service's (0) and the approvals' (1). */
    private const val OPEN_REQUEST = 2
    private const val KEEP_GOING_REQUEST = 0
    private val registered = AtomicBoolean(false)

    /**
     * Once per process, on the main thread after `Native.init` (`Core.init`): removes a
     * notification left by an earlier process (the pause is in memory, so a new process is
     * never paused) and reports each foreground change to the core. An observer added while
     * the process is already started gets `onStart` at once.
     */
    fun register(ctx: Context) {
        val app = ctx.applicationContext
        if (!registered.compareAndSet(false, true)) return
        show(app, paused = false)
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = Native.uiVisible(true)

            override fun onStop(owner: LifecycleOwner) = Native.uiVisible(false)
        })
    }

    /** Posts the paused notification ([paused]) or removes it. Returns promptly; any thread. */
    fun show(ctx: Context, paused: Boolean) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        if (!paused) {
            nm.cancel(NOTIFICATION_TAG, NOTIFICATION_ID)
            return
        }
        AgentService.createChannel(ctx)
        nm.notify(NOTIFICATION_TAG, NOTIFICATION_ID, build(ctx))
    }

    fun build(ctx: Context): Notification {
        val open = PendingIntent.getActivity(
            ctx,
            OPEN_REQUEST,
            Intent(ctx, MainActivity::class.java).setIdentifier(NOTIFICATION_TAG),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val keepGoing = NotificationCompat.Action.Builder(null, KEEP_GOING, keepGoingPending(ctx))
            .setAuthenticationRequired(true)
            .build()
        return NotificationCompat.Builder(ctx, AgentService.CHANNEL)
            .setSmallIcon(android.R.drawable.ic_media_pause)
            .setContentTitle(TITLE)
            .setContentText("Open PiDroid or tap Keep going to continue.")
            .setContentIntent(open)
            .setAutoCancel(true)
            .addAction(keepGoing)
            .build()
    }

    /** The explicit broadcast to [AwakeReceiver]. */
    fun keepGoingIntent(ctx: Context): Intent =
        Intent(ctx, AwakeReceiver::class.java).setIdentifier(NOTIFICATION_TAG)

    fun keepGoingPending(ctx: Context, flags: Int = 0): PendingIntent? =
        PendingIntent.getBroadcast(ctx, KEEP_GOING_REQUEST, keepGoingIntent(ctx), PendingIntent.FLAG_IMMUTABLE or flags)
}
