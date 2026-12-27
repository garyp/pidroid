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
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.pidroid.MainActivity
import app.pidroid.Routes
import org.json.JSONException
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The question notifications: one per question waiting for the user (tag = its id), shown only
 * while the app process is in the background. Each opens its conversation, where the question
 * is answered; there are no actions. The title is Rust's and names who asks; the question's text
 * is never shown. It has its own channel and icon, apart from the approvals'.
 */
object QuestionNotifier {
    const val CHANNEL = "questions"
    private const val TAG = "Pidroid"
    private const val NOTIFICATION_ID = 1
    private const val NONE = "{\"questions\":[]}"

    private val main = Handler(Looper.getMainLooper())

    @Volatile
    private var last: String = NONE

    @Volatile
    private var app: Context? = null
    private val registered = AtomicBoolean(false)

    /**
     * Question ids whose notification already alerted: a re-post is silent. An id is never
     * reused, and one past Rust's newest five comes back silently, so none is dropped.
     */
    private val alerted = mutableSetOf<String>()

    /** Once per process, on the main thread: follows the app between foreground and background. */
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

    /** The waiting questions changed to [json]. Keeps it and posts on the main thread; any thread. */
    fun show(ctx: Context, json: String) {
        if (app == null) app = ctx.applicationContext
        last = json
        main.post { app?.let { post(it, last, ApprovalNotifier.foreground()) } }
    }

    /** Makes the shade match [json]: nothing in the [foreground], else one per listed question. */
    fun post(ctx: Context, json: String, foreground: Boolean) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        val list = try {
            val a = JSONObject(json).getJSONArray("questions")
            (0 until a.length()).map { a.getJSONObject(it) }
        } catch (e: JSONException) {
            Log.e(TAG, "questions: bad list from the core: $e")
            return
        }
        val shown = nm.activeNotifications.filter {
            it.id == NOTIFICATION_ID && it.notification.channelId == CHANNEL && it.tag != null
        }
        val wanted = if (foreground) emptySet() else list.map { it.getString("id") }.toSet()
        for (s in shown) if (s.tag !in wanted) nm.cancel(s.tag, NOTIFICATION_ID)
        if (wanted.isEmpty()) return
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL, "Questions", NotificationManager.IMPORTANCE_HIGH).apply {
                description = "The assistant or an extension asks you something"
            },
        )
        val already = shown.map { it.tag }.toSet()
        for (q in list) {
            val id = q.getString("id")
            if (id in already) continue
            val silent = synchronized(alerted) { !alerted.add(id) }
            nm.notify(id, NOTIFICATION_ID, build(ctx, q, silent))
        }
    }

    /** The notification for question [q] (`{"id","conversationId","title"}`). */
    fun build(ctx: Context, q: JSONObject, silent: Boolean = false): Notification {
        val open = PendingIntent.getActivity(
            ctx,
            0,
            Intent(ctx, MainActivity::class.java)
                // Keeps each conversation's intent apart.
                .setIdentifier("question/${q.getString("conversationId")}")
                .putExtra(MainActivity.EXTRA_ROUTE, Routes.chat(q.getString("conversationId")))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_menu_help)
            .setContentTitle(q.getString("title"))
            .setContentText("Open PiDroid to answer.")
            .setContentIntent(open)
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setSilent(silent)
            .build()
    }
}
