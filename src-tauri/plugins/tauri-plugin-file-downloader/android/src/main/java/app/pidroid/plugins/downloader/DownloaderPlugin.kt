// tauri-plugin-file-downloader — Android implementation.
//
// Deliberately self-contained: no PiDroid-specific imports or references.
//
// This class is now a THIN IPC CLIENT (migrated off android.app.DownloadManager
// — see docs/superpowers/specs/2026-08-06-uidt-download-engine-design.md).
// All real download work happens in the `:downloader` process's
// DownloadEngine, reached via DownloadEngineBindService's Messenger. This
// class binds to that service, forwards every @Command as a
// DownloadIpcProtocol message, and relays events back to the caller's
// Channel<DownloadEvent> — the guest-js/Rust wire surface is unchanged
// apart from the new forceRestart command (see Wire Contract Changes in
// the design spec).
package app.pidroid.plugins.downloader

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.RemoteException
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@InvokeArg
class StartDownloadArgs {
    lateinit var url: String
    lateinit var relativePath: String
    var headers: Map<String, String>? = null
    var allowMetered: Boolean? = null
    var title: String? = null
    var description: String? = null
    lateinit var onEvent: Channel
}

@InvokeArg
class WatchDownloadArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

@InvokeArg
class DownloadIdArgs {
    var downloadId: Long = 0
}

@InvokeArg
class ForceResumeArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

@InvokeArg
class ForceRestartArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

private data class DownloadEventPayload(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val reason: String? = null,
    val absolutePath: String? = null,
)

private data class DownloadEntryPayload(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val absolutePath: String? = null,
)

@TauriPlugin
class DownloaderPlugin(private val activity: Activity) : Plugin(activity) {
    private val ctx: Context
        get() = activity.applicationContext

    // downloadId -> Channel, for relaying DownloadEngine events to the
    // right caller-supplied Channel. watchDownload/forceResume/forceRestart
    // all (re)register here; a single EVT_DOWNLOAD_EVENT fan-out handles
    // every registered id. Also pruned at reconnect time (see
    // requestSnapshot's reconciliation closure) so a downloadId the
    // :downloader process's DownloadEngine no longer knows about after a
    // restart — e.g. one that didn't survive it, per Task 4's
    // PERMANENT_FAILURE-doesn't-survive-restart caveat — doesn't sit here
    // forever with no future EVT_DOWNLOAD_EVENT ever coming to clear it.
    private val channels = ConcurrentHashMap<Long, Channel>()

    // Fix round 1 (whole-branch review): every command used to hand the
    // engine service a BRAND-NEW one-shot Messenger as its replyTo.
    // DownloadEngineBindService.handleCommand unconditionally adds every
    // replyTo it sees into its replyTargets set and only ever removes an
    // entry on RemoteException (process death) — never after an ordinary
    // successful one-shot reply — so every startDownload/forceResume/
    // forceRestart/listDownloads call permanently grew that set for the
    // rest of the :downloader process's life, with broadcastEvent()
    // iterating the whole (ever-growing) set on every future
    // EVT_DOWNLOAD_EVENT. Fixed by reusing this ONE persistent
    // incomingMessenger as replyTo for every command (matching what
    // sendFireAndForget/requestSnapshot already did) and correlating each
    // async reply back to the right waiting caller locally, via the
    // pendingCommandReplies/pendingSnapshotReplies FIFO queues below —
    // safe because DownloadIpcProtocol's replies carry no caller-supplied
    // correlation id (there is no KEY_REQUEST_ID), so replies can only be
    // matched to callers by send order, which Messenger/Binder preserves
    // end-to-end for messages sent from the same thread to the same
    // target: every @Command here runs on Tauri's single JS-bridge
    // dispatch thread (PluginManager.runCommand, called synchronously via
    // JNI — see the deferred Important #3 finding), and
    // DownloadEngineBindService.handleCommand handles each incoming
    // message and sends its reply synchronously before processing the
    // next one, so reply order always mirrors send order.
    private val pendingCommandReplies = ConcurrentLinkedQueue<(Message) -> Unit>()
    // Same FIFO-correlation idea, kept in a separate queue from
    // pendingCommandReplies because EVT_SNAPSHOT is a disjoint msg.what
    // from EVT_COMMAND_RESULT/EVT_COMMAND_ERROR. Both listDownloads() and
    // requestSnapshot() (the latter for reconnect-time `channels`
    // reconciliation, not for returning anything to a caller) push a
    // callback here. Note requestSnapshot() runs on the ServiceConnection
    // callback thread (Android's default: the main UI thread) rather than
    // Tauri's JS-bridge dispatch thread that every @Command runs on, so its
    // send isn't covered by the same same-thread ordering guarantee
    // pendingCommandReplies' doc comment relies on — a mismatched pop here
    // (e.g. listDownloads()'s callback consuming a reconnect snapshot, or
    // vice versa) is possible but harmless, since both are always a
    // legitimate current engine snapshot; see requestSnapshot()'s own
    // reconciliation closure for how it stays safe even when reordered.
    private val pendingSnapshotReplies = ConcurrentLinkedQueue<(Message) -> Unit>()

    private var outgoingMessenger: Messenger? = null
    private val bindLatch = CountDownLatch(1)

    private val incomingHandler = Handler(Looper.getMainLooper()) { msg ->
        when (msg.what) {
            DownloadIpcProtocol.EVT_DOWNLOAD_EVENT -> handleEvent(msg)
            DownloadIpcProtocol.EVT_COMMAND_RESULT, DownloadIpcProtocol.EVT_COMMAND_ERROR ->
                pendingCommandReplies.poll()?.invoke(msg)
            DownloadIpcProtocol.EVT_SNAPSHOT -> pendingSnapshotReplies.poll()?.invoke(msg)
        }
        true
    }
    private val incomingMessenger = Messenger(incomingHandler)

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            outgoingMessenger = Messenger(binder)
            bindLatch.countDown()
            requestSnapshot()
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            outgoingMessenger = null
        }
    }

    init {
        val intent = Intent("app.pidroid.plugins.downloader.BIND_ENGINE").apply { setPackage(ctx.packageName) }
        ctx.bindService(intent, connection, Context.BIND_AUTO_CREATE)
    }

    override fun onDestroy(activity: AppCompatActivity) {
        try {
            ctx.unbindService(connection)
        } catch (e: IllegalArgumentException) {
            // Already unbound — fine.
        }
    }

    @Command
    fun startDownload(invoke: Invoke) {
        val args = invoke.parseArgs(StartDownloadArgs::class.java)
        val data = Bundle().apply {
            putString(DownloadIpcProtocol.KEY_URL, args.url)
            putString(DownloadIpcProtocol.KEY_RELATIVE_PATH, args.relativePath)
            args.headers?.let { h -> putBundle(DownloadIpcProtocol.KEY_HEADERS, Bundle().apply { h.forEach { (k, v) -> putString(k, v) } }) }
            putBoolean(DownloadIpcProtocol.KEY_ALLOW_METERED, args.allowMetered ?: false)
            args.title?.let { putString(DownloadIpcProtocol.KEY_TITLE, it) }
            args.description?.let { putString(DownloadIpcProtocol.KEY_DESCRIPTION, it) }
        }
        sendCommandAwaitingResult(DownloadIpcProtocol.CMD_START_DOWNLOAD, data, invoke) { downloadId ->
            channels[downloadId] = args.onEvent
            invoke.resolve(JSObject().put("downloadId", downloadId))
        }
    }

    @Command
    fun watchDownload(invoke: Invoke) {
        val args = invoke.parseArgs(WatchDownloadArgs::class.java)
        channels[args.downloadId] = args.onEvent
        invoke.resolve()
    }

    @Command
    fun forceResume(invoke: Invoke) {
        val args = invoke.parseArgs(ForceResumeArgs::class.java)
        val data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) }
        sendCommandAwaitingResult(DownloadIpcProtocol.CMD_FORCE_RESUME, data, invoke) { downloadId ->
            channels[downloadId] = args.onEvent
            invoke.resolve(JSObject().put("downloadId", downloadId))
        }
    }

    @Command
    fun forceRestart(invoke: Invoke) {
        val args = invoke.parseArgs(ForceRestartArgs::class.java)
        val data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) }
        sendCommandAwaitingResult(DownloadIpcProtocol.CMD_FORCE_RESTART, data, invoke) { downloadId ->
            channels[downloadId] = args.onEvent
            invoke.resolve(JSObject().put("downloadId", downloadId))
        }
    }

    @Command
    fun listDownloads(invoke: Invoke) {
        // Uses the same snapshot path init()/onServiceConnected uses —
        // request fresh and wait briefly rather than caching, so a caller
        // always sees current state.
        awaitBind()
        val messenger = outgoingMessenger ?: run { invoke.resolveObject(emptyList<DownloadEntryPayload>()); return }
        val latch = CountDownLatch(1)
        var result: List<DownloadEntryPayload> = emptyList()
        pendingSnapshotReplies.add { msg ->
            val entries = msg.data.getParcelableArrayList<Bundle>(DownloadIpcProtocol.KEY_ENTRIES) ?: arrayListOf()
            result = entries.map { b ->
                DownloadEntryPayload(
                    downloadId = b.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID),
                    status = b.getString(DownloadIpcProtocol.KEY_STATUS)!!,
                    bytesDownloaded = b.getLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED),
                    totalBytes = b.getLong(DownloadIpcProtocol.KEY_TOTAL_BYTES),
                    absolutePath = b.getString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH),
                )
            }
            latch.countDown()
        }
        val msg = Message.obtain(null, DownloadIpcProtocol.CMD_REQUEST_SNAPSHOT).apply { replyTo = incomingMessenger }
        try {
            messenger.send(msg)
        } catch (e: RemoteException) {
            pendingSnapshotReplies.poll() // the entry we just added — it will never be answered now
            invoke.resolveObject(emptyList<DownloadEntryPayload>())
            return
        }
        latch.await(2, TimeUnit.SECONDS)
        invoke.resolveObject(result)
    }

    @Command
    fun cancelDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        sendFireAndForget(DownloadIpcProtocol.CMD_CANCEL_DOWNLOAD, Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) })
        channels.remove(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun removeDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        sendFireAndForget(DownloadIpcProtocol.CMD_REMOVE_DOWNLOAD, Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) })
        channels.remove(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun getDownloadsRoot(invoke: Invoke) {
        invoke.resolve(JSObject().put("path", File(ctx.getExternalFilesDir(null), "downloads").absolutePath))
    }

    /**
     * Called once right after every successful (re)bind. Two purposes: (1)
     * re-registers `incomingMessenger` into the (possibly freshly
     * respawned) service's `replyTargets`, so future EVT_DOWNLOAD_EVENT
     * broadcasts keep reaching this client — the real reattachment path
     * (unchanged from before this fix round); (2) reconciles `channels`
     * against the fresh snapshot once it arrives, pruning any downloadId
     * the (possibly restarted) engine no longer knows about — see
     * `channels`'s own doc comment for why that pruning matters.
     *
     * The reconciliation only removes ids that were ALREADY in `channels`
     * at the moment this request was sent (`staleCandidates`, captured
     * synchronously below) and are absent from the reply — never anything
     * added afterward. This matters because this function runs on the
     * `ServiceConnection` callback thread (Android's default: the main UI
     * thread), not the JS-bridge dispatch thread every @Command runs on, so
     * this call's send is NOT covered by the same same-thread
     * send-order-is-reply-order guarantee `pendingCommandReplies` relies
     * on: without the `staleCandidates` intersection, a `startDownload()`
     * racing this reconnect could have its brand-new `channels` entry
     * pruned by a stale pre-reconnect snapshot reply that simply hadn't
     * arrived yet — silently dropping a live, actively-downloading
     * Channel's future events. Restricting removal to entries that
     * predate the request closes that specific race regardless of reply
     * ordering.
     */
    private fun requestSnapshot() {
        val messenger = outgoingMessenger ?: return
        val staleCandidates = channels.keys.toSet()
        pendingSnapshotReplies.add { msg ->
            val entries = msg.data.getParcelableArrayList<Bundle>(DownloadIpcProtocol.KEY_ENTRIES) ?: arrayListOf()
            val liveIds = entries.mapTo(mutableSetOf()) { it.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID) }
            channels.keys.removeAll(staleCandidates - liveIds)
        }
        val msg = Message.obtain(null, DownloadIpcProtocol.CMD_REQUEST_SNAPSHOT).apply { replyTo = incomingMessenger }
        try {
            messenger.send(msg)
        } catch (e: RemoteException) {
            pendingSnapshotReplies.poll() // the entry we just added — it will never be answered now
            // Service not ready yet — the caller's own listDownloads()/
            // watchDownload() calls are the real reattachment path; this
            // is best-effort only.
        }
    }

    private fun awaitBind() {
        bindLatch.await(2, TimeUnit.SECONDS)
    }

    private fun sendFireAndForget(what: Int, data: Bundle) {
        awaitBind()
        val messenger = outgoingMessenger ?: return
        val msg = Message.obtain(null, what).apply { this.data = data; replyTo = incomingMessenger }
        try {
            messenger.send(msg)
        } catch (e: RemoteException) {
            // Best-effort — a cancel/remove for a download the engine
            // process already lost (e.g. it was force-stopped) has
            // nothing left to cancel anyway.
        }
    }

    private fun sendCommandAwaitingResult(what: Int, data: Bundle, invoke: Invoke, onResult: (Long) -> Unit) {
        awaitBind()
        val messenger = outgoingMessenger
        if (messenger == null) {
            invoke.reject("download engine service is not bound")
            return
        }
        pendingCommandReplies.add { msg ->
            when (msg.what) {
                DownloadIpcProtocol.EVT_COMMAND_RESULT -> onResult(msg.data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID))
                DownloadIpcProtocol.EVT_COMMAND_ERROR -> invoke.reject(msg.data.getString(DownloadIpcProtocol.KEY_ERROR_MESSAGE) ?: "unknown error")
            }
        }
        val msg = Message.obtain(null, what).apply { this.data = data; replyTo = incomingMessenger }
        try {
            messenger.send(msg)
        } catch (e: RemoteException) {
            pendingCommandReplies.poll() // the entry we just added — it will never be answered now
            invoke.reject("download engine service is not bound: ${e.message}")
        }
    }

    private fun handleEvent(msg: Message) {
        val data = msg.data
        val downloadId = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
        val channel = channels[downloadId] ?: return
        val status = data.getString(DownloadIpcProtocol.KEY_STATUS)!!
        val payload = DownloadEventPayload(
            downloadId = downloadId,
            status = status,
            bytesDownloaded = data.getLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED),
            totalBytes = data.getLong(DownloadIpcProtocol.KEY_TOTAL_BYTES),
            reason = data.getString(DownloadIpcProtocol.KEY_REASON),
            absolutePath = data.getString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH),
        )
        channel.sendObject(payload)
        if (status == "complete" || status == "failed") channels.remove(downloadId)
    }
}
