package app.pidroid.plugins.downloader

import android.app.Service
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.RemoteException
import java.util.concurrent.ConcurrentHashMap.newKeySet

/**
 * The Messenger bind target the main process's `DownloaderPlugin` binds
 * to. Translates `DownloadIpcProtocol` command messages into
 * `DownloadEngine` calls, and relays `DownloadEngine` events back to
 * every currently-registered `replyTo` Messenger.
 *
 * Runs in the `:downloader` process (declared in AndroidManifest.xml,
 * Step 4). Separate from `DownloadUidtJobService` because
 * `JobService.onBind()` is reserved by the framework — see that class's
 * doc comment.
 */
class DownloadEngineBindService : Service() {
    private val replyTargets = newKeySet<Messenger>()
    private val engineListener: (DownloadEventSnapshot) -> Unit = { snapshot -> broadcastEvent(snapshot) }

    private val incomingHandler = Handler(Looper.getMainLooper()) { msg ->
        handleCommand(msg)
        true
    }
    private val messenger = Messenger(incomingHandler)

    override fun onCreate() {
        super.onCreate()
        DownloadEngine.init(applicationContext)
        DownloadEngine.addListener(engineListener)
    }

    override fun onDestroy() {
        DownloadEngine.removeListener(engineListener)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder = messenger.binder

    /**
     * Every branch below is a direct synchronous call into one of
     * `DownloadEngine`'s public command-entry methods (`startDownload`,
     * `forceResume`, `forceRestart`, `cancelDownload`, `removeDownload`,
     * `listDownloads`, reached via `sendSnapshot`). Those are NOT covered
     * by DownloadEngine's own internal safety net -- that net only wraps
     * the transfer-loop/attempt-execution path (see `handleResponse`'s
     * outer guard), not these entry points. In particular `startDownload`
     * can throw `IllegalArgumentException` for two distinct reasons (an
     * out-of-root relativePath, or a live download already owning that
     * relativePath under a different url -- see `DownloadEngine`'s "Note
     * for Task 6" doc comment). An uncaught exception here would crash the
     * whole `:downloader` process over what should be a normal "reply with
     * an error" case, so each call site gets its own try/catch and replies
     * with EVT_COMMAND_ERROR carrying the exception's message rather than
     * letting it propagate out of this Handler callback.
     */
    private fun handleCommand(msg: Message) {
        val data = msg.data
        val replyTo = msg.replyTo
        if (replyTo != null) replyTargets.add(replyTo)
        when (msg.what) {
            DownloadIpcProtocol.CMD_START_DOWNLOAD -> {
                try {
                    val id = DownloadEngine.startDownload(
                        url = data.getString(DownloadIpcProtocol.KEY_URL)!!,
                        relativePath = data.getString(DownloadIpcProtocol.KEY_RELATIVE_PATH)!!,
                        headers = data.getBundle(DownloadIpcProtocol.KEY_HEADERS)?.let { b -> b.keySet().associateWith { b.getString(it)!! } },
                        allowMetered = data.getBoolean(DownloadIpcProtocol.KEY_ALLOW_METERED, false),
                        title = data.getString(DownloadIpcProtocol.KEY_TITLE),
                        description = data.getString(DownloadIpcProtocol.KEY_DESCRIPTION),
                    )
                    replyResult(replyTo, id)
                } catch (e: Exception) {
                    replyError(replyTo, e.message ?: "startDownload failed")
                }
            }
            DownloadIpcProtocol.CMD_FORCE_RESUME -> {
                val id = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
                try {
                    val result = DownloadEngine.forceResume(id)
                    if (result != null) replyResult(replyTo, result) else replyError(replyTo, "no persisted request metadata for downloadId $id — cannot force-resume")
                } catch (e: Exception) {
                    replyError(replyTo, e.message ?: "forceResume failed")
                }
            }
            DownloadIpcProtocol.CMD_FORCE_RESTART -> {
                val id = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
                try {
                    val result = DownloadEngine.forceRestart(id)
                    if (result != null) replyResult(replyTo, result) else replyError(replyTo, "no persisted request metadata for downloadId $id — cannot force-restart")
                } catch (e: Exception) {
                    replyError(replyTo, e.message ?: "forceRestart failed")
                }
            }
            DownloadIpcProtocol.CMD_CANCEL_DOWNLOAD -> {
                val id = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
                try {
                    DownloadEngine.cancelDownload(id)
                    // Whole-branch review fix round 3: this command family
                    // used to reply only on failure (via the catch block
                    // below), never on success — the only two commands in
                    // this whole handler with that asymmetry. DownloaderPlugin
                    // client's reply-correlation model (a single FIFO queue,
                    // one entry pushed per outgoing message expecting any
                    // reply) requires every accepted command to reply exactly
                    // once, success or failure, or the next unrelated reply
                    // gets silently consumed by this command's still-pending
                    // queue entry. Reuses the same EVT_COMMAND_RESULT/
                    // KEY_DOWNLOAD_ID shape every other command's success
                    // reply already uses — no new protocol constants needed.
                    replyResult(replyTo, id)
                } catch (e: Exception) {
                    replyError(replyTo, e.message ?: "cancelDownload failed")
                }
            }
            DownloadIpcProtocol.CMD_REMOVE_DOWNLOAD -> {
                val id = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
                try {
                    DownloadEngine.removeDownload(id)
                    // See CMD_CANCEL_DOWNLOAD's fix round 3 comment above —
                    // same reasoning applies here.
                    replyResult(replyTo, id)
                } catch (e: Exception) {
                    replyError(replyTo, e.message ?: "removeDownload failed")
                }
            }
            DownloadIpcProtocol.CMD_PAUSE_DOWNLOAD -> {
                val id = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
                try {
                    DownloadEngine.pauseDownload(id)
                    // Same "reply on success too" shape CMD_CANCEL_DOWNLOAD's
                    // fix round 3 comment explains above — pauseDownload is
                    // void/no-throw but this handler still owes exactly one
                    // reply per accepted command, or the next unrelated reply
                    // gets silently consumed by this command's still-pending
                    // queue entry.
                    replyResult(replyTo, id)
                } catch (e: Exception) {
                    replyError(replyTo, e.message ?: "pauseDownload failed")
                }
            }
            DownloadIpcProtocol.CMD_UNPAUSE_DOWNLOAD -> {
                val id = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
                try {
                    val result = DownloadEngine.unpauseDownload(id)
                    if (result != null) replyResult(replyTo, result) else replyError(replyTo, "no persisted request metadata for downloadId $id — cannot unpause")
                } catch (e: Exception) {
                    replyError(replyTo, e.message ?: "unpauseDownload failed")
                }
            }
            DownloadIpcProtocol.CMD_SWEEP_ORPHANED_FILES -> {
                try {
                    val dir = data.getString(DownloadIpcProtocol.KEY_SWEEP_DIR) ?: ""
                    val keep = data.getStringArray(DownloadIpcProtocol.KEY_KEEP_PATHS)?.toSet() ?: emptySet()
                    val deleted = DownloadEngine.sweepOrphanedFiles(dir, keep)
                    // Reuse the EVT_COMMAND_RESULT/KEY_DOWNLOAD_ID reply shape to
                    // carry the deleted-file count back (this command has no
                    // downloadId) — one reply per accepted command, as elsewhere.
                    replyResult(replyTo, deleted.toLong())
                } catch (e: Exception) {
                    replyError(replyTo, e.message ?: "sweepOrphanedFiles failed")
                }
            }
            DownloadIpcProtocol.CMD_REQUEST_SNAPSHOT -> {
                if (replyTo != null) {
                    try {
                        sendSnapshot(replyTo)
                    } catch (e: Exception) {
                        replyError(replyTo, e.message ?: "listDownloads failed")
                    }
                }
            }
        }
    }

    private fun replyResult(replyTo: Messenger?, downloadId: Long) {
        val reply = Message.obtain(null, DownloadIpcProtocol.EVT_COMMAND_RESULT)
        reply.data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, downloadId) }
        trySend(replyTo, reply)
    }

    private fun replyError(replyTo: Messenger?, message: String) {
        val reply = Message.obtain(null, DownloadIpcProtocol.EVT_COMMAND_ERROR)
        reply.data = Bundle().apply { putString(DownloadIpcProtocol.KEY_ERROR_MESSAGE, message) }
        trySend(replyTo, reply)
    }

    private fun sendSnapshot(replyTo: Messenger) {
        val entries = ArrayList(DownloadEngine.listDownloads().map { entry ->
            Bundle().apply {
                putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, entry.downloadId)
                putString(DownloadIpcProtocol.KEY_STATUS, entry.status)
                putLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED, entry.bytesDownloaded)
                putLong(DownloadIpcProtocol.KEY_TOTAL_BYTES, entry.totalBytes)
                entry.absolutePath?.let { putString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH, it) }
            }
        })
        val reply = Message.obtain(null, DownloadIpcProtocol.EVT_SNAPSHOT)
        reply.data = Bundle().apply { putParcelableArrayList(DownloadIpcProtocol.KEY_ENTRIES, entries) }
        trySend(replyTo, reply)
    }

    private fun broadcastEvent(snapshot: DownloadEventSnapshot) {
        val data = Bundle().apply {
            putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, snapshot.downloadId)
            putString(DownloadIpcProtocol.KEY_STATUS, snapshot.status)
            putLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED, snapshot.bytesDownloaded)
            putLong(DownloadIpcProtocol.KEY_TOTAL_BYTES, snapshot.totalBytes)
            snapshot.reason?.let { putString(DownloadIpcProtocol.KEY_REASON, it) }
            snapshot.absolutePath?.let { putString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH, it) }
        }
        val stale = mutableListOf<Messenger>()
        for (target in replyTargets) {
            val msg = Message.obtain(null, DownloadIpcProtocol.EVT_DOWNLOAD_EVENT)
            msg.data = data
            try {
                target.send(msg)
            } catch (e: RemoteException) {
                stale.add(target) // main process died/unbound — drop it
            }
        }
        stale.forEach { replyTargets.remove(it) }
    }

    private fun trySend(replyTo: Messenger?, msg: Message) {
        if (replyTo == null) return
        try {
            replyTo.send(msg)
        } catch (e: RemoteException) {
            replyTargets.remove(replyTo)
        }
    }
}
