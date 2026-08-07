package app.pidroid.plugins.downloader

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/**
 * `BroadcastReceiver` target for the notification's Pause/Resume/Cancel
 * `Notification.Action`s (see `DownloadEngine.actionsFor`). Declared with
 * `android:process=":downloader"` in this plugin's `AndroidManifest.xml` —
 * the SAME process `DownloadUidtJobService`/`DownloadEngineBindService` run
 * in — specifically so `onReceive` can call straight into `DownloadEngine`'s
 * pause/unpause/cancel entry points, no Messenger IPC hop needed (unlike
 * everything `DownloaderPlugin.kt`, which lives in the main process, has to
 * route through `DownloadEngineBindService`).
 *
 * Three actions are distinguished by the `Intent`'s own `action` string
 * (`ACTION_PAUSE`/`ACTION_RESUME`/`ACTION_CANCEL`) rather than an extra —
 * simpler to read off a captured `Intent`, and (see [pausePendingIntent] et
 * al.) it doubles as half of this receiver's `PendingIntent` collision-
 * avoidance scheme. Each intent also carries the target `downloadId` as a
 * `Long` extra under [DownloadIpcProtocol.KEY_DOWNLOAD_ID] — that constant
 * is a plain `"downloadId"` string key with no Messenger-specific meaning,
 * so reusing it here (rather than minting a second constant for the exact
 * same concept) is safe and avoids a needless duplicate.
 *
 * `PendingIntent`s are built with explicit, component-targeted `Intent`s
 * (`Intent(context, DownloadActionReceiver::class.java)`) rather than an
 * implicit action-only `Intent` matched via an `<intent-filter>` — see the
 * manifest entry's own comment for why. Combined with `android:exported =
 * "false"`, only this app's own `PendingIntent`s (minted here) can ever
 * reach [onReceive].
 */
class DownloadActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val downloadId = intent.getLongExtra(DownloadIpcProtocol.KEY_DOWNLOAD_ID, -1L)
        if (downloadId <= 0L) {
            Log.w(TAG, "onReceive: missing/invalid downloadId extra for action ${intent.action}; ignoring")
            return
        }
        // Defensive, not load-bearing in practice: the :downloader process
        // only exists at all because a job (DownloadUidtJobService.onStartJob)
        // or a bind (DownloadEngineBindService.onCreate) already started it,
        // and both call DownloadEngine.init() before anything else can run
        // in this process. But a BroadcastReceiver has no guarantee ANY
        // other component in its process has run first by the time
        // onReceive is invoked -- init()'s own `if (initialized) return`
        // guard makes this call free once that has already happened, so
        // there's no reason not to call it defensively here too.
        DownloadEngine.init(context.applicationContext)
        when (intent.action) {
            ACTION_PAUSE -> DownloadEngine.pauseDownload(downloadId)
            ACTION_RESUME -> {
                try {
                    DownloadEngine.unpauseDownload(downloadId)
                } catch (e: IllegalStateException) {
                    // unpauseDownload throws when JobScheduler refuses the
                    // job (see its own doc comment). A BroadcastReceiver's
                    // onReceive throwing is a hard crash of this process --
                    // log and let the download stay paused; the user can
                    // tap Resume again.
                    Log.w(TAG, "onReceive: unpauseDownload($downloadId) was refused; leaving it paused", e)
                }
            }
            ACTION_CANCEL -> DownloadEngine.cancelDownload(downloadId)
            else -> Log.w(TAG, "onReceive: unrecognized action ${intent.action}; ignoring")
        }
    }

    companion object {
        private const val TAG = "DownloadActionReceiver"

        const val ACTION_PAUSE = "app.pidroid.plugins.downloader.ACTION_PAUSE"
        const val ACTION_RESUME = "app.pidroid.plugins.downloader.ACTION_RESUME"
        const val ACTION_CANCEL = "app.pidroid.plugins.downloader.ACTION_CANCEL"

        /** Per-action offset folded into the `PendingIntent` request code —
         * see [requestCodeFor]. */
        private const val OFFSET_PAUSE = 1
        private const val OFFSET_RESUME = 2
        private const val OFFSET_CANCEL = 3

        /**
         * Collision-avoidance scheme for the three `PendingIntent`s a single
         * download can have live at once (Pause/Resume are mutually
         * exclusive per download, but a stale one can still be sitting in
         * the system's `PendingIntent` table from a previous notification
         * refresh, and Cancel always coexists with whichever of the two is
         * showing).
         *
         * Request code = `downloadId.toInt() * 10 + actionOffset`
         * (`actionOffset` one of [OFFSET_PAUSE]/[OFFSET_RESUME]/
         * [OFFSET_CANCEL], i.e. 1/2/3). `downloadId.toInt()` truncates a
         * `Long` to `Int`, same as this plugin already does everywhere else
         * an id needs to become a 32-bit key (`NotificationManager.cancel
         * (downloadId.toInt())`, `JobInfo.Builder(downloadId.toInt(), ...)`
         * in `UidtScheduler`) -- this engine's id space is already assumed
         * to fit an `Int` without collision, so this reuses that existing
         * assumption rather than introducing a new one.
         *
         * Why this avoids the real collision hazard: two `PendingIntent`s
         * are considered "the same" by the system (and `FLAG_UPDATE_CURRENT`
         * will silently replace one's extras with the other's) iff their
         * target component, request code, AND `Intent.filterEquals()`
         * (action/data/type/categories -- NOT extras) all match. Relying on
         * the `downloadId` extra alone to distinguish two `PendingIntent`s
         * that otherwise share a component/request code/action would be
         * exactly that hazard: extras are NOT compared, so a Pause
         * `PendingIntent` for downloadId=5 built with request code 0 and a
         * Pause `PendingIntent` for downloadId=7 also built with request
         * code 0 WOULD collide (same component, same request code, same
         * action string "ACTION_PAUSE" -> `filterEquals` true), and
         * whichever was minted more recently would silently win, making a
         * tap on download 5's Pause button actually pause download 7.
         * Folding `downloadId` into the request code itself (not just the
         * extras) makes the request codes themselves distinct per
         * downloadId, which is sufficient on its own -- the action-string
         * distinctness is not even load-bearing here, but multiplying by 10
         * and adding a small per-action offset keeps a given download's
         * three PendingIntents (and any two different downloads') from ever
         * landing on the same integer, with a comfortable margin below
         * `Int` overflow for any realistic downloadId.
         */
        private fun requestCodeFor(downloadId: Long, actionOffset: Int): Int =
            downloadId.toInt() * 10 + actionOffset

        private fun buildPendingIntent(context: Context, action: String, downloadId: Long, actionOffset: Int): PendingIntent {
            val intent = Intent(context, DownloadActionReceiver::class.java).apply {
                this.action = action
                putExtra(DownloadIpcProtocol.KEY_DOWNLOAD_ID, downloadId)
            }
            return PendingIntent.getBroadcast(
                context,
                requestCodeFor(downloadId, actionOffset),
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        }

        fun pausePendingIntent(context: Context, downloadId: Long): PendingIntent =
            buildPendingIntent(context, ACTION_PAUSE, downloadId, OFFSET_PAUSE)

        fun resumePendingIntent(context: Context, downloadId: Long): PendingIntent =
            buildPendingIntent(context, ACTION_RESUME, downloadId, OFFSET_RESUME)

        fun cancelPendingIntent(context: Context, downloadId: Long): PendingIntent =
            buildPendingIntent(context, ACTION_CANCEL, downloadId, OFFSET_CANCEL)
    }
}
