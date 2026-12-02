package app.pidroid.notify

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.pidroid.MainActivity
import app.pidroid.Routes
import org.json.JSONException
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The approval notifications (spec §7.3, §7.9): one per pending approval (tag = approval id)
 * for the oldest five, with Rust's title and text, and one summary, "N more approvals waiting"
 * (tag [MORE_TAG]), for the rest; shown only while the app process is in the background.
 *
 * Rust hands every new pending list to [show] (`HostBridge.showApprovals`) while it holds the
 * Inbox lock, so [show] only stores it and schedules the work on the main thread; nothing here
 * calls back into the core synchronously. Posting is throttled to once per [THROTTLE_MS], so
 * approval churn cannot flood the shade. The actions, "Allow once" (only when the card takes it),
 * "Allow site for 1 hour" (also only for a web page request, Rust's `siteAllowed`: the request's
 * whole origin, any request to it, for one hour) and "Deny", need the device unlocked and go to the
 * non-exported [ApprovalReceiver] through explicit, immutable `PendingIntent`s; every other scope
 * is chosen in the app.
 */
object ApprovalNotifier {
    const val CHANNEL = "approvals"
    const val EXTRA_ID = "app.pidroid.approval.id"
    const val EXTRA_ALLOW = "app.pidroid.approval.allow"
    /** True for "Allow site for 1 hour" (with [EXTRA_ALLOW] true). */
    const val EXTRA_SITE = "app.pidroid.approval.site"
    private const val TAG = "Pidroid"
    /** The notification id under each approval's tag. */
    private const val NOTIFICATION_ID = 1
    private const val THROTTLE_MS = 250L
    /** The content intent's request code: distinct from the agent service's (0). */
    private const val OPEN_REQUEST = 1
    /** The summary notification's tag (approval ids start `apr_`). */
    const val MORE_TAG = "approvals-more"

    /** The empty list: no approval pending. */
    private const val NONE = "{\"approvals\":[],\"more\":0}"

    private val main = Handler(Looper.getMainLooper())

    /** The last list Rust gave ([show]); re-posted when the app goes to the background. */
    @Volatile
    private var last: String = NONE

    @Volatile
    private var app: Context? = null
    private val scheduled = AtomicBoolean(false)

    /**
     * Approval ids whose notification already alerted once: a re-post (after a background
     * switch, or of one the user swiped away) is silent. Pruned to the current list.
     */
    private val alerted = mutableSetOf<String>()

    /**
     * The summary alerted since `more` was last 0: its re-posts (after a swipe, or a return from
     * the foreground) are silent. Guarded by [alerted]'s lock.
     */
    private var moreAlerted = false
    private val registered = AtomicBoolean(false)

    private val flush = Runnable {
        scheduled.set(false)
        app?.let { post(it, last, foreground()) }
    }

    /**
     * Once per process, on the main thread (`Core.init`, main process only): re-posts the last
     * list when the process goes to the background ([ProcessLifecycleOwner] debounces that by
     * 700 ms, so activity transitions do not flicker) and cancels every approval notification
     * when it comes to the foreground.
     */
    fun register(ctx: Context) {
        app = ctx.applicationContext
        if (!registered.compareAndSet(false, true)) return
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                app?.let { post(it, last, foreground = true) }
            }

            override fun onStop(owner: LifecycleOwner) {
                app?.let { post(it, last, foreground = false) }
            }
        })
    }

    /**
     * The pending approvals changed to [json]
     * (`{"approvals":[{"id","tool","title","text","onceAllowed","siteAllowed"}],"more":n}`: the oldest five
     * and how many more; an empty list cancels them all). Keeps it and posts it within [THROTTLE_MS] on the main
     * thread, unless the app is in the foreground then. Returns at once; any thread.
     */
    fun show(ctx: Context, json: String) {
        if (app == null) app = ctx.applicationContext
        last = json
        if (scheduled.compareAndSet(false, true)) main.postDelayed(flush, THROTTLE_MS)
    }

    /** Whether the app process is in the foreground (some activity started, J4). */
    fun foreground(): Boolean =
        ProcessLifecycleOwner.get().lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)

    /**
     * Makes the shade match [json]: in the [foreground], no approval notification at all;
     * otherwise those whose approval left the list are cancelled and missing ones posted
     * (shown ones are left alone), and the summary shows while `more` is above 0. Each
     * approval alerts once: a re-post is silent.
     */
    fun post(ctx: Context, json: String, foreground: Boolean) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        val shown = nm.activeNotifications.filter {
            it.id == NOTIFICATION_ID && it.notification.channelId == CHANNEL && it.tag != null
        }
        val (list, more) = try {
            val o = JSONObject(json)
            val a = o.getJSONArray("approvals")
            (0 until a.length()).map { a.getJSONObject(it) } to o.getInt("more")
        } catch (e: JSONException) {
            Log.e(TAG, "approvals: bad list from the core: $e")
            return
        }
        if (more <= 0) synchronized(alerted) { moreAlerted = false }
        val ids = if (foreground) emptySet() else list.map { it.getString("id") }.toSet()
        val keep = if (!foreground && more > 0) ids + MORE_TAG else ids
        for (s in shown) if (s.tag !in keep) nm.cancel(s.tag, NOTIFICATION_ID)
        synchronized(alerted) { alerted.retainAll(list.map { it.getString("id") }.toSet()) }
        if (foreground || (list.isEmpty() && more <= 0)) return
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL, "Approvals", NotificationManager.IMPORTANCE_HIGH).apply {
                description = "PiDroid asks before the agent does something new"
            },
        )
        val already = shown.map { it.tag }.toSet()
        for (a in list) {
            val id = a.getString("id")
            if (id in already) continue
            val silent = synchronized(alerted) { !alerted.add(id) }
            nm.notify(id, NOTIFICATION_ID, build(ctx, a, silent))
        }
        // Updated in place as the count changes; it alerts only when first posted, until `more`
        // drops to 0 again.
        if (more > 0) {
            val silent = synchronized(alerted) { moreAlerted.also { moreAlerted = true } }
            nm.notify(MORE_TAG, NOTIFICATION_ID, buildMore(ctx, more, silent))
        }
    }

    /**
     * The summary for [more] approvals past the oldest five: no actions; tapping opens the Inbox.
     * [silent] for a re-post while it already alerted (`NotificationCompat.Builder.setSilent`).
     */
    fun buildMore(ctx: Context, more: Int, silent: Boolean = false): Notification {
        val title = if (more == 1) "1 more approval waiting" else "$more more approvals waiting"
        return NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_lock_lock)
            .setContentTitle(title)
            .setContentText("Open the Inbox to answer them.")
            .setContentIntent(openInbox(ctx))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setSilent(silent)
            .build()
    }

    /** Opens the app on the Inbox (an immutable activity intent). */
    private fun openInbox(ctx: Context): PendingIntent = PendingIntent.getActivity(
        ctx,
        OPEN_REQUEST,
        Intent(ctx, MainActivity::class.java)
            .setIdentifier("approvals")
            .putExtra(MainActivity.EXTRA_ROUTE, Routes.INBOX)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE,
    )

    /** Cancels approval [id]'s notification (it was answered). */
    fun cancel(ctx: Context, id: String) {
        ctx.getSystemService(NotificationManager::class.java).cancel(id, NOTIFICATION_ID)
    }

    /** Whether approval [id]'s notification has alerted (its re-posts are silent). */
    fun hasAlerted(id: String): Boolean = synchronized(alerted) { id in alerted }

    /** The lock screen's version: no tool, parameter or other runtime-chosen text. */
    const val PUBLIC_TITLE = "PiDroid needs your approval"

    /**
     * The notification for approval [a] (`{"id","tool","title","text","onceAllowed","siteAllowed"}`);
     * [silent] for a re-post of one that already alerted.
     */
    fun build(ctx: Context, a: JSONObject, silent: Boolean = false): Notification {
        val id = a.getString("id")
        val title = a.getString("title")
        val text = a.getString("text")
        val open = openInbox(ctx)
        // The lock screen shows only this; the request itself needs an unlock.
        val public = NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_lock_lock)
            .setContentTitle(PUBLIC_TITLE)
            .build()
        val b = NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_lock_lock)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setContentIntent(open)
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(public)
            // A re-post neither sounds nor peeks, whatever the channel's importance.
            .setSilent(silent)
        val once = a.optBoolean("onceAllowed")
        if (once) b.addAction(answerAction(ctx, id, allow = true))
        if (once && a.optBoolean("siteAllowed")) b.addAction(answerAction(ctx, id, allow = true, site = true))
        b.addAction(answerAction(ctx, id, allow = false))
        return b.build()
    }

    private fun answerAction(ctx: Context, id: String, allow: Boolean, site: Boolean = false): NotificationCompat.Action {
        val pi = PendingIntent.getBroadcast(
            ctx,
            requestCode(id, allow, site),
            answerIntent(ctx, id, allow, site),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val title = when {
            site -> "Allow site for 1 hour"
            allow -> "Allow once"
            else -> "Deny"
        }
        return NotificationCompat.Action.Builder(null, title, pi)
            .setAuthenticationRequired(true)
            .build()
    }

    /** The explicit broadcast to [ApprovalReceiver] answering [id]; its identifier keeps each (id, action) apart. */
    fun answerIntent(ctx: Context, id: String, allow: Boolean, site: Boolean = false): Intent =
        Intent(ctx, ApprovalReceiver::class.java)
            .setIdentifier("$id/${action(allow, site)}")
            .putExtra(EXTRA_ID, id)
            .putExtra(EXTRA_ALLOW, allow)
            .putExtra(EXTRA_SITE, site)

    private fun action(allow: Boolean, site: Boolean): Int = when {
        !allow -> 0
        site -> 2
        else -> 1
    }

    /** The request code of [id]'s action: distinct for its three actions. */
    fun requestCode(id: String, allow: Boolean, site: Boolean = false): Int = 3 * id.hashCode() + action(allow, site)
}
