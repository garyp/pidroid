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
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The notifications for what waits for the user: one per alert in the list Rust gives, shown only
 * while the app process is in the background
 * (docs/superpowers/specs/2026-12-29-waiting-on-you-design.md, sections 5.2 to 5.5).
 *
 * Rust writes every word and says where a tap leads and which actions there are; this object only
 * draws. All it knows of the kinds is how each channel looks ([CHANNELS]).
 *
 * Rust hands every new list to [show] (`HostBridge.showAsks`) while it holds the Inbox lock, so
 * [show] only stores it and schedules the work on the main thread; nothing here calls back into the
 * core synchronously. Posting waits [THROTTLE_MS], so a burst of changes is one update: Android may
 * drop updates that come faster
 * (https://developer.android.com/develop/ui/views/notifications/build-notification#Updating).
 *
 * An approval's actions need the device unlocked and go to the non-exported [ApprovalReceiver]
 * through explicit, immutable `PendingIntent`s; every other scope is chosen in the app.
 */
object AskNotifier {
    const val EXTRA_ID = "app.pidroid.approval.id"
    const val EXTRA_ALLOW = "app.pidroid.approval.allow"
    /** True for "Allow site for 1 hour" (with [EXTRA_ALLOW] true). */
    const val EXTRA_SITE = "app.pidroid.approval.site"
    /** The tag of the alert that counts the approvals without one of their own. */
    const val MORE_TAG = "approvals-more"
    private const val TAG = "Pidroid"
    /** The notification id under each alert's tag. */
    private const val NOTIFICATION_ID = 1
    private const val THROTTLE_MS = 250L
    /** The content intents' request code: distinct from the agent service's (0). */
    private const val OPEN_REQUEST = 1

    /** The empty list: nothing waits. */
    private const val NONE = "[]"

    /** How a channel looks in Android's settings, and its notifications' icon. */
    private class Channel(val name: String, val description: String, val importance: Int, val icon: Int)

    /** By channel id. The user's settings hang on the ids, so they never change. */
    private val CHANNELS = mapOf(
        "approvals" to Channel(
            "Approvals",
            "PiDroid asks before the agent does something new",
            NotificationManager.IMPORTANCE_HIGH,
            android.R.drawable.ic_lock_lock,
        ),
        "questions" to Channel(
            "Questions",
            "The assistant or an extension asks you something",
            NotificationManager.IMPORTANCE_HIGH,
            android.R.drawable.ic_menu_help,
        ),
        // A review holds nothing up, so it makes a sound and does not pop up.
        "reviews" to Channel(
            "Reviews",
            "The assistant has made something for you to review",
            NotificationManager.IMPORTANCE_DEFAULT,
            android.R.drawable.ic_menu_view,
        ),
    )

    /** Rust's names for the actions. */
    private val ACTIONS = mapOf(
        "allow-once" to ApprovalAction.ALLOW_ONCE,
        "allow-site" to ApprovalAction.ALLOW_SITE,
        "deny" to ApprovalAction.DENY,
    )

    /** One alert of the list, Rust's `waker::Alert`. */
    private class Alert(o: JSONObject) {
        val tag: String = o.getString("tag")
        val channel: String = o.getString("channel")
        val title: String = o.getString("title")
        val text: String = o.getString("text")
        /** The lock screen's title; null leaves its version to Android. */
        val publicTitle: String? = if (o.isNull("publicTitle")) null else o.getString("publicTitle")
        /** Whether the lock screen shows it whole. */
        val public: Boolean = o.getBoolean("public")
        val route: String = o.getString("route")
        val actions: List<ApprovalAction> =
            o.getJSONArray("actions").let { a -> (0 until a.length()).mapNotNull { ACTIONS[a.getString(it)] } }
    }

    private val main = Handler(Looper.getMainLooper())

    /** The last list Rust gave ([show]); posted again when the app goes to the background. */
    @Volatile
    private var last: String = NONE

    @Volatile
    private var app: Context? = null
    private val scheduled = AtomicBoolean(false)
    private val registered = AtomicBoolean(false)

    /**
     * The tags whose notification has alerted: posting one again (after a background switch, or
     * after the user swiped it away) is silent. A tag names one item for good, so it stays here
     * after it left the list. [MORE_TAG] is the exception: it goes with the summary, and the next
     * summary, about other approvals, alerts.
     */
    private val alerted = mutableSetOf<String>()

    /**
     * Per channel, the tags and titles the last background post listed; empty after the app was in
     * the foreground.
     */
    private var posted: Map<String, Set<Pair<String, String>>> = emptyMap()

    private val flush = Runnable {
        scheduled.set(false)
        app?.let { post(it, last, foreground()) }
    }

    /**
     * Once per process, on the main thread (`Core.init`, main process only): posts the last list
     * when the process goes to the background ([ProcessLifecycleOwner] debounces that by 700 ms, so
     * activity transitions do not flicker) and cancels every notification when it comes to the
     * foreground.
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
     * What waits changed to [json], an array of alerts (`waker::Alert`; empty cancels every
     * notification). Keeps it and posts it within [THROTTLE_MS] on the main thread, unless the app
     * is in the foreground then. Returns at once; any thread.
     */
    fun show(ctx: Context, json: String) {
        if (app == null) app = ctx.applicationContext
        last = json
        if (scheduled.compareAndSet(false, true)) main.postDelayed(flush, THROTTLE_MS)
    }

    /** Whether the app process is in the foreground (some activity started). */
    private fun foreground(): Boolean =
        ProcessLifecycleOwner.get().lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)

    /**
     * Makes the shade match [json]: nothing in the [foreground]; otherwise the notifications whose
     * alert left the list are cancelled and missing ones posted. One that shows is left alone unless
     * its title changed. Each tag alerts once ([alerted]); one the user swiped away comes back only
     * when its channel's alerts change, or after the app was in the foreground.
     */
    fun post(ctx: Context, json: String, foreground: Boolean) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        val list = try {
            val a = JSONArray(json)
            (0 until a.length()).map { Alert(a.getJSONObject(it)) }
        } catch (e: JSONException) {
            Log.e(TAG, "asks: bad list from the core: $e")
            return
        }
        val tags = list.map { it.tag }.toSet()
        if (MORE_TAG !in tags) synchronized(alerted) { alerted.remove(MORE_TAG) }
        val shown = nm.activeNotifications
            .filter { it.id == NOTIFICATION_ID && it.notification.channelId in CHANNELS && it.tag != null }
            .associate { it.tag to it.notification.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() }
        for (tag in shown.keys) if (foreground || tag !in tags) nm.cancel(tag, NOTIFICATION_ID)
        if (foreground) {
            posted = emptyMap()
            return
        }
        val listed = list.groupBy { it.channel }.mapValues { (_, alerts) -> alerts.map { it.tag to it.title }.toSet() }
        for (a in list) {
            val channel = CHANNELS[a.channel]
            if (channel == null) {
                Log.e(TAG, "asks: no channel ${a.channel}")
                continue
            }
            if (shown[a.tag] == a.title) continue
            if (a.tag !in shown && listed[a.channel] == posted[a.channel] && hasAlerted(a.tag)) continue
            nm.createNotificationChannel(
                NotificationChannel(a.channel, channel.name, channel.importance).apply { description = channel.description },
            )
            val silent = synchronized(alerted) { !alerted.add(a.tag) }
            nm.notify(a.tag, NOTIFICATION_ID, build(ctx, a, channel.icon, silent))
        }
        posted = listed
    }

    /** Cancels the notification of the item [tag] (it was answered). */
    fun cancel(ctx: Context, tag: String) {
        ctx.getSystemService(NotificationManager::class.java).cancel(tag, NOTIFICATION_ID)
    }

    /** Whether [tag]'s notification has alerted (posting it again is silent). */
    fun hasAlerted(tag: String): Boolean = synchronized(alerted) { tag in alerted }

    private fun build(ctx: Context, a: Alert, icon: Int, silent: Boolean): Notification {
        val b = NotificationCompat.Builder(ctx, a.channel)
            .setSmallIcon(icon)
            .setContentTitle(a.title)
            .setContentText(a.text)
            .setContentIntent(open(ctx, a.route))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setVisibility(if (a.public) NotificationCompat.VISIBILITY_PUBLIC else NotificationCompat.VISIBILITY_PRIVATE)
            // Neither sounds nor peeks, whatever the channel's importance.
            .setSilent(silent)
        if (a.publicTitle != null) {
            b.setPublicVersion(
                NotificationCompat.Builder(ctx, a.channel).setSmallIcon(icon).setContentTitle(a.publicTitle).build(),
            )
        }
        // Whoever answers from the shade must be able to read all of what is asked.
        if (a.actions.isNotEmpty()) b.setStyle(NotificationCompat.BigTextStyle().bigText(a.text))
        for (action in a.actions) b.addAction(answerAction(ctx, a.tag, action))
        return b.build()
    }

    /** Opens the app at [route] (an immutable activity intent); `HostChannel` checks the route. */
    private fun open(ctx: Context, route: String): PendingIntent = PendingIntent.getActivity(
        ctx,
        OPEN_REQUEST,
        Intent(ctx, MainActivity::class.java)
            // Keeps each route's intent apart: Android compares them without their extras.
            .setIdentifier("ask/$route")
            .putExtra(MainActivity.EXTRA_ROUTE, route)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE,
    )

    private fun answerAction(ctx: Context, id: String, action: ApprovalAction): NotificationCompat.Action {
        val pi = PendingIntent.getBroadcast(
            ctx,
            requestCode(id, action.allow, action.site),
            answerIntent(ctx, id, action.allow, action.site),
            PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Action.Builder(null, action.title, pi)
            .setAuthenticationRequired(true)
            .build()
    }

    /** The explicit broadcast to [ApprovalReceiver] answering [id]; its identifier keeps each (id, action) apart. */
    fun answerIntent(ctx: Context, id: String, allow: Boolean, site: Boolean = false): Intent =
        Intent(ctx, ApprovalReceiver::class.java)
            .setIdentifier("$id/${number(allow, site)}")
            .putExtra(EXTRA_ID, id)
            .putExtra(EXTRA_ALLOW, allow)
            .putExtra(EXTRA_SITE, site)

    private fun number(allow: Boolean, site: Boolean): Int = when {
        !allow -> 0
        site -> 2
        else -> 1
    }

    /** The request code of [id]'s action: distinct for its three actions. */
    fun requestCode(id: String, allow: Boolean, site: Boolean = false): Int = 3 * id.hashCode() + number(allow, site)
}
