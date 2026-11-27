package app.pidroid.notify

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import android.util.Log
import app.pidroid.core.Native
import org.json.JSONException
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * An approval notification's "Allow once" or "Deny" (extras [ApprovalNotifier.EXTRA_ID] and
 * [ApprovalNotifier.EXTRA_ALLOW]), reached only through the notification's explicit, immutable
 * `PendingIntent` (not exported) after the device was unlocked. Answers for scope `once` on a
 * background thread ([goAsync]); a stale or already answered id is harmless.
 */
class ApprovalReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(ApprovalNotifier.EXTRA_ID)
        if (id == null) {
            Log.w(TAG, "approval answer without an id; ignored")
            return
        }
        val allow = intent.getBooleanExtra(ApprovalNotifier.EXTRA_ALLOW, false)
        // Null when called directly (the self-test), not from a broadcast.
        val pending = goAsync()
        val app = context.applicationContext
        thread(name = "approval-answer") {
            try {
                answer(app, id, allow)
            } finally {
                pending?.finish()
            }
        }
    }

    private fun answer(ctx: Context, id: String, allow: Boolean) {
        try {
            // This broadcast may have started the process: give the agent a moment to boot.
            val end = SystemClock.elapsedRealtime() + START_WAIT_MS
            while (JSONObject(Native.status()).optString("status") == "starting" && SystemClock.elapsedRealtime() < end) {
                Thread.sleep(100)
            }
            val out = JSONObject(Native.answerApproval(id, allow, "once"))
            val code = out.optString("code")
            if (out.optBoolean("ok") || code == "already_answered") {
                ApprovalNotifier.cancel(ctx, id)
                Log.i(TAG, "approval $id answered from its notification (${if (allow) "allow" else "deny"} once${if (code.isEmpty()) "" else ", $code"})")
            } else {
                Log.w(TAG, "approval $id: the answer from its notification failed: $out")
            }
        } catch (e: JSONException) {
            Log.e(TAG, "approval $id: bad reply: $e")
        }
    }

    private companion object {
        const val TAG = "Pidroid"
        /** Within `goAsync`'s 10 s budget. */
        const val START_WAIT_MS = 8_000L
    }
}
