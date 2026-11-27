package app.pidroid.device

import android.Manifest
import android.app.Notification
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ShareCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import app.pidroid.MainActivity
import app.pidroid.ResumedActivity
import app.pidroid.Routes
import org.json.JSONException
import org.json.JSONObject
import java.io.File
import java.security.SecureRandom

/**
 * `pidroid:device`'s actions on Android (plan 1d Task 9), called by Rust through
 * `HostBridge.deviceCall` once it has validated and authorized them (`core/.../device.rs`).
 *
 * - `share` `{realPath, mime, name}` or `{text, title?}`: the Sharesheet, built with
 *   `ShareCompat.IntentBuilder` ("Send simple data", developer.android.com): the builder adds
 *   the `ClipData` and the read grant for the `FileProvider` URI (authority
 *   `${applicationId}.files`, which `res/xml/file_paths.xml` limits to `vfs/files`,
 *   `vfs/workspace` and `vfs/inbox`). In the background no app may start an activity
 *   ("Restrictions on starting activities from the background"), so the chooser waits behind a
 *   notification on [CHANNEL]: a tap on a system-sent `PendingIntent` may start it.
 * - `notify.post` `{title, text, conversationId?}`: an agent notification on [CHANNEL] with the
 *   sub-text [SUB_TEXT] (F10); tapping it opens `chat:<conversationId>` (or the Inbox).
 *
 * Every content intent has its own identifier (`chat:<id>`, `share:<16 random hex>`): a
 * `PendingIntent` lookup ignores extras, so without one a notification could reuse another's
 * intent (P0-2). Each notification has its own tag, so they stack.
 */
object DeviceProvider {
    /** The agent's own channel ("From the agent", default importance): not the service's `agent` (P0-1). */
    const val CHANNEL = "agent_messages"
    const val SUB_TEXT = "From the agent"
    /** The notification id under each agent notification's tag (`agent:<hex>` or `share:<hex>`). */
    const val NOTIFICATION_ID = 2
    /** The request code of every content intent here; their identifiers keep them apart. */
    const val REQUEST = 2
    const val SHARE_PREFIX = "share:"
    const val AGENT_PREFIX = "agent:"
    private const val MAX_ERROR_CHARS = 500

    private val random = SecureRandom()

    /** The `FileProvider` authority (`AndroidManifest.xml`). */
    fun authority(ctx: Context): String = "${ctx.packageName}.files"

    /**
     * Runs [op] with [args]; [foreground] is whether an activity of the app is resumed
     * ([ResumedActivity.any], re-checked on the main thread before a start). Returns `{"shown":"activity"|"notification"}`, or
     * `{"error": message}` for a refusal Android or these checks gave.
     */
    fun call(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject = try {
        val shown = when (op) {
            "share" -> share(ctx, args, foreground)
            "notify.post" -> notify(ctx, args)
            else -> throw IllegalArgumentException("unknown device op")
        }
        JSONObject().put("shown", shown)
    } catch (e: IllegalArgumentException) {
        error(e)
    } catch (e: JSONException) {
        error(e)
    } catch (e: ActivityNotFoundException) {
        error(e)
    } catch (e: SecurityException) {
        error(e)
    }

    private fun error(e: Exception): JSONObject =
        JSONObject().put("error", (e.message ?: e.toString()).take(MAX_ERROR_CHARS))

    /**
     * The share chooser for [args] (`{realPath, mime, name}` or `{text, title?}`): what [call]
     * starts or puts behind a notification. Nothing is launched.
     */
    fun buildShareIntent(ctx: Context, args: JSONObject): Intent {
        val b = ShareCompat.IntentBuilder(ctx)
        if (args.has("realPath")) {
            val file = File(args.getString("realPath"))
            val name = args.optString("name").ifEmpty { file.name }
            // Throws IllegalArgumentException for a file outside file_paths.xml's roots.
            val uri = FileProvider.getUriForFile(ctx, authority(ctx), file, name)
            b.setType(args.optString("mime").ifEmpty { "application/octet-stream" }).setStream(uri)
        } else {
            val text = args.getString("text")
            // Rust's caps again ([DeviceLimits]): nothing larger travels as an extra.
            require(DeviceLimits.shareTextFits(text)) { "text is over 100 KB" }
            b.setType("text/plain").setText(text)
            val title = args.optString("title")
            if (title.isNotEmpty()) {
                require(DeviceLimits.titleFits(title)) { "title is too long" }
                // The Sharesheet's preview title ("Send simple data", rich content previews).
                b.intent.putExtra(Intent.EXTRA_TITLE, title)
            }
        }
        return b.createChooserIntent()
    }

    /**
     * [foreground] is a hint ([ResumedActivity.any]): the chooser starts only from an activity
     * still resumed on the main thread ([ResumedActivity.start]). When none is (the app went to
     * the background, maybe under 700 ms ago), the share falls back to its notification, as in
     * the background: the brief's fallback, so a share is never dropped while the tool reports it.
     */
    private fun share(ctx: Context, args: JSONObject, foreground: Boolean): String {
        if (foreground && ResumedActivity.start(buildShareIntent(ctx, args))) return "activity"
        val chooser = buildShareIntent(ctx, args).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        checkCanPost(ctx)
        val tag = SHARE_PREFIX + randomHex()
        val what = if (args.has("realPath")) args.optString("name").ifEmpty { "a file" } else "a text"
        val open = PendingIntent.getActivity(ctx, REQUEST, chooser.setIdentifier(tag), PendingIntent.FLAG_IMMUTABLE)
        post(ctx, tag, base(ctx, "Tap to share $what", "Choose an app to send it to.").setContentIntent(open).build())
        return "notification"
    }

    private fun notify(ctx: Context, args: JSONObject): String {
        val title = args.getString("title")
        val text = args.getString("text")
        // F10, as Rust checks: the title cannot pose as PiDroid's own.
        require(DeviceLimits.notifyTitleOk(title)) { "bad title (empty, too long, or starting with PiDroid)" }
        require(DeviceLimits.notifyTextFits(text)) { "text is too long" }
        checkCanPost(ctx)
        val conversation = args.optString("conversationId")
        val route = (if (conversation.isEmpty()) null else Routes.chat(conversation)) ?: Routes.INBOX
        val open = PendingIntent.getActivity(ctx, REQUEST, openIntent(ctx, route), PendingIntent.FLAG_IMMUTABLE)
        val n = base(ctx, title, text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setContentIntent(open)
            .build()
        post(ctx, AGENT_PREFIX + randomHex(), n)
        return "notification"
    }

    /**
     * The activity intent a tap on an agent notification sends: [MainActivity] on [route], with
     * [route] as its identifier (`chat:<id>`; `agent-inbox` for the Inbox, apart from the
     * approvals' `approvals`).
     */
    fun openIntent(ctx: Context, route: String): Intent =
        Intent(ctx, MainActivity::class.java)
            .setIdentifier(if (route == Routes.INBOX) "agent-inbox" else route)
            .putExtra(MainActivity.EXTRA_ROUTE, route)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)

    /** An agent notification on [CHANNEL]: marked [SUB_TEXT]; the lock screen shows only that. */
    private fun base(ctx: Context, title: String, text: String): NotificationCompat.Builder {
        val public = NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle(SUB_TEXT)
            .build()
        return NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle(title)
            .setContentText(text)
            .setSubText(SUB_TEXT)
            .setAutoCancel(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(public)
    }

    /** Refuses when PiDroid may not post (no POST_NOTIFICATIONS, or notifications turned off). */
    private fun checkCanPost(ctx: Context) {
        val granted = ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        if (!granted || !NotificationManagerCompat.from(ctx).areNotificationsEnabled()) {
            throw SecurityException("PiDroid's notifications are turned off")
        }
    }

    private fun post(ctx: Context, tag: String, n: Notification) {
        val nm = NotificationManagerCompat.from(ctx)
        nm.createNotificationChannel(
            NotificationChannelCompat.Builder(CHANNEL, NotificationManagerCompat.IMPORTANCE_DEFAULT)
                .setName("From the agent")
                .setDescription("Notifications the agent posts, and shares waiting for a tap")
                .build(),
        )
        if (ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            throw SecurityException("PiDroid's notifications are turned off")
        }
        nm.notify(tag, NOTIFICATION_ID, n)
    }

    private fun randomHex(): String {
        val b = ByteArray(8)
        random.nextBytes(b)
        return b.joinToString("") { "%02x".format(it) }
    }
}
