package app.pidroid.notify

import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import android.util.Log
import app.pidroid.core.Native
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * An approval notification's "Allow once", "Allow site for 1 hour" or "Deny" (extras
 * [ApprovalNotifier.EXTRA_ID], [ApprovalNotifier.EXTRA_ALLOW] and [ApprovalNotifier.EXTRA_SITE]),
 * reached only through the notification's explicit, immutable `PendingIntent` (not exported).
 * Answers for scope `once` (`site-1h` for the site) on a background thread ([goAsync]); a stale
 * or already answered id is harmless. Rust decides: it refuses `site-1h` for an approval that
 * is not a web page request.
 *
 * The actions require authentication (`setAuthenticationRequired`), so System UI asks for the
 * unlock first. A notification listener or companion app can fire the same PendingIntent
 * without that prompt, so an answer that arrives while the device is locked is refused here
 * (logged, the notification stays). With no secure lock screen (none, or swipe) the device is
 * never "locked" and the actions run without authentication: there is nothing to authenticate.
 */
class ApprovalReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val received = SystemClock.elapsedRealtime()
        val id = intent.getStringExtra(ApprovalNotifier.EXTRA_ID)
        if (id == null) {
            Log.w(TAG, "approval answer without an id; ignored")
            return
        }
        val allow = intent.getBooleanExtra(ApprovalNotifier.EXTRA_ALLOW, false)
        val site = intent.getBooleanExtra(ApprovalNotifier.EXTRA_SITE, false)
        val app = context.applicationContext
        val locked = app.getSystemService(KeyguardManager::class.java).isDeviceLocked
        // Null when called directly (the self-test), not from a broadcast.
        val pending = goAsync()
        thread(name = "approval-answer") {
            try {
                answer(app, id, allow, locked, received, site)
            } finally {
                pending?.finish()
            }
        }
    }

    companion object {
        private const val TAG = "Pidroid"

        /**
         * How long after [onReceive] the answer may wait for a starting core. A `goAsync`
         * receiver must finish within the broadcast timeout (10 s for a foreground broadcast,
         * longer for the background one a notification action sends); this leaves room for the
         * answer itself under the shorter one.
         */
        private const val START_WAIT_MS = 8_000L

        /** The JNI scope string for a notification answer: `site-1h` for "Allow site for 1 hour". */
        fun scope(allow: Boolean, site: Boolean): String = if (allow && site) "site-1h" else "once"

        /**
         * Answers approval [id] once ([allow] or deny; with [site], its whole site), unless the
         * device was [locked] when the broadcast arrived ([received], `elapsedRealtime`). Cancels
         * the notification on `ok` or `already_answered`; otherwise logs and leaves it. Returns
         * whether it answered.
         */
        fun answer(
            ctx: Context,
            id: String,
            allow: Boolean,
            locked: Boolean,
            received: Long = SystemClock.elapsedRealtime(),
            site: Boolean = false,
        ): Boolean {
            if (locked) {
                Log.w(TAG, "approval $id: an answer arrived while the device is locked; refused")
                return false
            }
            return try {
                // This broadcast may have started the process: give the agent a moment to boot.
                val end = received + START_WAIT_MS
                while (JSONObject(Native.status()).optString("status") == "starting" && SystemClock.elapsedRealtime() < end) {
                    Thread.sleep(100)
                }
                val scope = scope(allow, site)
                val out = JSONObject(Native.answerApproval(id, allow, scope))
                val code = out.optString("code")
                if (out.optBoolean("ok") || code == "already_answered") {
                    ApprovalNotifier.cancel(ctx, id)
                    Log.i(TAG, "approval $id answered from its notification (${if (allow) "allow" else "deny"} $scope${if (code.isEmpty()) "" else ", $code"})")
                    true
                } else {
                    Log.w(TAG, "approval $id: the answer from its notification failed: $out")
                    false
                }
            } catch (e: Exception) {
                Log.e(TAG, "approval $id: answering failed: $e")
                false
            }
        }
    }
}
