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
import android.os.HandlerThread
import android.os.IBinder
import android.os.Message
import android.os.Messenger
import android.os.RemoteException
import java.util.concurrent.Executor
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

@InvokeArg
class UnpauseDownloadArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

@InvokeArg
class SweepOrphanedFilesArgs {
    /** Downloads-root-relative directory to sweep. */
    lateinit var relativeDir: String
    /** Downloads-root-relative paths the sweep must preserve. */
    lateinit var keepPaths: List<String>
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

private const val MAX_BUFFERED_IDS = 16
private const val MAX_BUFFERED_EVENTS_PER_ID = 8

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

    // Task 12 (2026-08-07 emulator-test fix round): DownloadEngine's initial
    // classification event for a download can reach handleEvent BEFORE the
    // caller's Channel is registered for that id. DownloadEngineBindService
    // broadcasts EVT_DOWNLOAD_EVENT for the engine's emitCurrentState() call
    // (made during e.g. CMD_START_DOWNLOAD's handling) before it sends the
    // command's own EVT_COMMAND_RESULT reply -- but startDownload/
    // forceResume/forceRestart only call registerChannel() from inside that
    // reply's closure. A download that starts already network-blocked
    // (blocked_no_network / blocked_metered) emits exactly that one
    // classification and nothing further until connectivity changes, so
    // dropping it strands the caller with events=[] forever -- a real
    // production bug (a download started with no network never notifies the
    // UI), not just a test artifact. Buffer per-id and flush on
    // registration. Bounded so a stray broadcast for an id this client never
    // registers (e.g. a late duplicate for an already-completed, channel-
    // removed download) can't grow it without limit.
    private val channelLock = Any()
    private val bufferedEvents = LinkedHashMap<Long, ArrayDeque<DownloadEventPayload>>()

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
    // incomingMessenger as replyTo for every command, and correlating each
    // async reply back to the right waiting caller locally via
    // pendingReplies, a single FIFO queue of "what to do with whatever
    // reply arrives next" closures.
    //
    // Fix round 2 (whole-branch review): the first attempt at this used
    // TWO queues, split by expected reply type (one for
    // EVT_COMMAND_RESULT/EVT_COMMAND_ERROR, one for EVT_SNAPSHOT). That
    // broke because DownloadIpcProtocol reuses EVT_COMMAND_ERROR across
    // EVERY command family, including CMD_REQUEST_SNAPSHOT's own
    // server-side failure path (see DownloadEngineBindService's
    // CMD_REQUEST_SNAPSHOT branch — sendSnapshot() throwing, e.g. a real
    // TransactionTooLargeException from a large download history exceeding
    // Binder's ~1MB transaction ceiling, replies with EVT_COMMAND_ERROR,
    // not a snapshot-specific error type). An EVT_COMMAND_ERROR reply to a
    // snapshot request would have been routed to the WRONG queue,
    // misrouting into an unrelated in-flight command AND leaving the real
    // snapshot caller's queue entry stuck forever. Separately,
    // cancelDownload/removeDownload (sendFireAndForget) never pushed a
    // closure into either queue at all, despite being able to receive an
    // EVT_COMMAND_ERROR reply too (CMD_CANCEL_DOWNLOAD/CMD_REMOVE_DOWNLOAD
    // are also wrapped in try/catch server-side) — that reply would always
    // steal whatever unrelated command happened to be at the head of
    // pendingCommandReplies.
    //
    // A single global queue fixes this because it reflects the one thing
    // actually guaranteed to be ordered: the sequence in which THIS client
    // sent messages on THIS Messenger, regardless of which reply TYPE the
    // server ultimately chooses for each one. EVERY call that sends a
    // message expecting any kind of reply — including sendFireAndForget's
    // callers, which mostly just want to hold their place in line and
    // ignore whatever comes back — pushes into this one queue via
    // sendAwaitingReply, and each pushed closure is written to handle
    // whichever reply type actually shows up for it.
    //
    // Ordering correctness: DownloadIpcProtocol's replies carry no
    // caller-supplied correlation id (there is no KEY_REQUEST_ID), so
    // replies can only be matched to callers by send order. Messenger/
    // Binder preserves order end-to-end for messages sent from the SAME
    // thread to the same target. Task 13 moved every command body's send
    // (startDownload/forceResume/forceRestart/cancelDownload/removeDownload/
    // listDownloads) off the main thread and onto [cmdThread] — a single
    // HandlerThread's Handler is itself a FIFO queue, and Tauri still
    // dispatches @Command calls one at a time on the main thread (posting
    // each body in turn), so [cmdThread] processes those posted bodies in
    // the same order the commands were issued, with
    // DownloadEngineBindService.handleCommand replying synchronously before
    // processing the next message — so among @Command-originated sends
    // alone, reply order still mirrors send order, exactly as when they ran
    // directly on the main thread. The one sender NOT on [cmdThread] is
    // requestSnapshot(), called from the ServiceConnection callback (which
    // this plugin runs on [ipcThread] — see [ipcThread]).
    // sendAwaitingReply closes that gap explicitly: it wraps "push the
    // closure" and "actually send the message" in one `synchronized(
    // sendLock)` block for EVERY caller, on EVERY thread — so no two sends
    // (regardless of origin thread) can ever interleave their push/send
    // steps relative to each other. Since the underlying transact() ioctl
    // for each send only ever runs while sendLock is held, the OS-level
    // submission order to the binder driver's per-target work queue is
    // forced to match pendingReplies' push order exactly, even across
    // threads — which is what makes global FIFO order a safe correlation
    // key here, not just an assumption.
    //
    // Fix round 3 (whole-branch review): a single global queue is still
    // only correct under one more invariant it silently assumed: every
    // ACCEPTED command replies EXACTLY ONCE, success or failure — never
    // zero times, never more than once. That was actually false for
    // CMD_CANCEL_DOWNLOAD/CMD_REMOVE_DOWNLOAD before this fix round: read
    // DownloadEngineBindService.handleCommand — those two branches called
    // NEITHER replyResult NOR replyError on success, only replyError in
    // their catch block on failure. A successful cancel/remove's
    // sendFireAndForget placeholder
    // closure therefore sat at the head of pendingReplies forever, and the
    // NEXT unrelated reply (for any other command) got popped into it and
    // silently swallowed — the real caller's Promise hung, or
    // listDownloads() stalled to its 2s timeout and returned an empty/
    // wrong result. This fired on essentially every successful cancel/
    // remove, not a rare race, since it required no concurrency at all —
    // just one MORE command being sent afterward. Fixed by making
    // DownloadEngineBindService.CMD_CANCEL_DOWNLOAD/CMD_REMOVE_DOWNLOAD
    // also call replyResult(replyTo, downloadId) on success — the same
    // EVT_COMMAND_RESULT/KEY_DOWNLOAD_ID shape every other command's
    // success reply already used, so no protocol change was needed, only
    // restoring the "always exactly one reply" invariant this whole design
    // depends on. sendFireAndForget's placeholder closure needed no
    // change: it already ignores `msg` entirely regardless of type (see
    // its own doc comment), so it now correctly consumes the newly-
    // restored success reply too.
    private val pendingReplies = ConcurrentLinkedQueue<(Message) -> Unit>()
    private val sendLock = Any()

    @Volatile private var outgoingMessenger: Messenger? = null

    /**
     * Re-armable bind gate (whole-branch review finding I6).
     *
     * This used to be a `val` one-shot `CountDownLatch(1)`. After
     * `onServiceDisconnected` the latch stayed at 0 forever, so `awaitBind()`
     * returned INSTANTLY while `outgoingMessenger` was null — every command
     * issued in the window between the `:downloader` process dying and
     * `BIND_AUTO_CREATE` respawning it failed immediately with "not bound"
     * instead of waiting the ~hundreds of ms the automatic rebind takes.
     * Replaced on disconnect with a fresh latch, so the gate closes again
     * and `awaitBind()` genuinely waits for the reconnect.
     *
     * `@Volatile` because it is swapped on [ipcThread] (the ServiceConnection
     * callback) and read from [cmdThread] (Task 13 — see its doc comment)
     * inside `awaitBind()`.
     */
    @Volatile private var bindLatch = CountDownLatch(1)

    /**
     * A dedicated thread for ALL inbound IPC — both `Messenger` replies/
     * events (via `incomingHandler`) and the `ServiceConnection` callbacks
     * (via `ipcExecutor`, passed to `bindService`).
     *
     * It MUST be a thread OTHER than the one that blocks waiting for those
     * callbacks — originally the main (UI) thread itself (since `@Command`
     * bodies used to run there directly), now [cmdThread] (Task 13 moved
     * every blocking wait — `listDownloads()`'s snapshot latch, `awaitBind()`'s
     * `bindLatch` — off the main thread and onto [cmdThread]; see its doc
     * comment). Android's defaults would deliver BOTH the Messenger reply (a
     * main-looper `Handler`) and the bind callback (`bindService` with no
     * executor) on the main thread — which would self-deadlock a `@Command`
     * blocking there directly (the original bug this thread split fixed),
     * and would ALSO deadlock [cmdThread]'s waits if this thread were ever
     * merged back into the main looper, since the main thread has nothing
     * else parking it and could freely run the callback — the point is that
     * delivery must happen on a thread OTHER than whichever one is parked
     * waiting, whichever thread that currently is. All state these callbacks
     * touch is already concurrency-safe (`channels`/`pendingReplies` are
     * concurrent collections; `outgoingMessenger`/`bindLatch` are
     * `@Volatile`), and `sendLock` still serialises every send regardless of
     * origin thread, so the FIFO correlation argument above is unaffected.
     */
    private val ipcThread = HandlerThread("pidroid-downloader-ipc").apply { start() }

    private val incomingHandler = Handler(ipcThread.looper) { msg ->
        // EVT_DOWNLOAD_EVENT is a broadcast from DownloadEngine to every
        // registered replyTarget, not a reply to any specific outgoing
        // message — it must never consume from pendingReplies.
        if (msg.what == DownloadIpcProtocol.EVT_DOWNLOAD_EVENT) {
            handleEvent(msg)
        } else {
            pendingReplies.poll()?.invoke(msg)
        }
        true
    }

    /** Runs `ServiceConnection` callbacks on [ipcThread] instead of the main
     * thread — see [ipcThread]. */
    private val ipcExecutor = Executor { command -> incomingHandler.post(command) }

    private val incomingMessenger = Messenger(incomingHandler)

    /**
     * Task 13 (2026-08-07 emulator-test fix round): the thread every
     * `@Command`'s BODY actually runs on.
     *
     * The three-thread invariant this class now maintains — state it here,
     * it is the crux:
     *  * **main (UI) thread** — where Tauri delivers `@Command` calls. Must
     *    NEVER block on IPC (blocking it >~5s triggers an ANR). Each
     *    `@Command` posts its body to [cmdThread] and returns immediately;
     *    `invoke` is resolved/rejected later, from [cmdThread] or
     *    [ipcThread] — Tauri's Android plugin layer supports resolving an
     *    `Invoke` asynchronously from any thread.
     *  * **[cmdThread]** — runs every command body: `awaitBind()`,
     *    `sendAwaitingReply(...)`, and (for `listDownloads`) the
     *    snapshot-reply latch wait. Blocking here is safe (it is not the UI
     *    thread), which is what lets `awaitBind()`'s timeout be raised to
     *    tolerate a COLD `:downloader` process start (a kill or whole-app
     *    relaunch), not just a warm rebind.
     *  * **[ipcThread]** (existing) — delivers `Messenger` replies/events
     *    and `ServiceConnection` callbacks, i.e. it is what counts down
     *    `bindLatch` (`onServiceConnected`) and the snapshot latch (via the
     *    reply closure). It MUST stay a thread distinct from [cmdThread]: if
     *    a command's `awaitBind`/latch wait ran on the SAME thread that must
     *    deliver the countdown, that is exactly the self-deadlock the
     *    [ipcThread] split (fix round above) removed — reintroducing it on a
     *    different thread would be the same bug wearing a new name.
     *
     * Root cause this fixes: after a `:downloader` process kill or a
     * whole-app relaunch, a command issued during the rebind window has to
     * wait for a genuinely COLD process start, which on a real device can
     * exceed the old 2s `awaitBind` timeout — so the command failed "not
     * bound" even though the engine reconnects moments later. The 2s could
     * not simply be raised while `awaitBind` ran on the main thread (ANR
     * risk); moving the wait to its own thread removes that ceiling.
     *
     * Single-threaded ONLY — a single `Handler` backed by one
     * `HandlerThread` is a FIFO queue, and Tauri dispatches `@Command`s one
     * at a time on the main thread, so posting bodies to this one queue
     * preserves inter-command send order, which `pendingReplies`' FIFO
     * correlation depends on (see its doc comment). A multi-thread executor
     * here would break that ordering guarantee.
     *
     * Tradeoff of that single-threadedness: command bodies also serialize
     * behind each other's BLOCKING waits, not just their sends. If one
     * command's `awaitBind()` is riding out a cold rebind (up to 10s), a
     * sibling command posted right after it doesn't even START its own wait
     * until the first body finishes — its effective latency is additive,
     * not just its own budget. This is expected, not a hang: it trades a
     * little post-kill/relaunch UI sluggishness for the FIFO correctness
     * this whole file depends on.
     */
    private val cmdThread = HandlerThread("pidroid-downloader-cmd").apply { start() }
    private val cmdHandler = Handler(cmdThread.looper)

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            outgoingMessenger = Messenger(binder)
            bindLatch.countDown()
            requestSnapshot()
        }

        /**
         * The `:downloader` process died (a crash, a Task-Manager
         * force-stop of just that process, or the system reclaiming it).
         * `BIND_AUTO_CREATE` will respawn and reconnect it automatically, so
         * this is a transient gap, not a teardown — but two pieces of state
         * MUST be reset for the reconnect to start clean:
         *
         * 1. `pendingReplies` (whole-branch review finding I3). Any command
         *    whose `messenger.send()` had already succeeded but whose reply
         *    never came back is now unanswerable — its closure would sit at
         *    the HEAD of the queue forever and swallow the next unrelated
         *    reply after the rebind, permanently desyncing the correlation
         *    (the exact bug class fix round 3 eliminated for a different
         *    trigger; see `pendingReplies`' doc comment). Drain them and
         *    hand each a synthetic EVT_COMMAND_ERROR, so every waiting
         *    `Invoke`/latch gets a definitive answer instead of hanging to
         *    its own timeout.
         * 2. `bindLatch` — see its doc comment.
         *
         * The drain happens under `sendLock`, which is what serialises
         * "push a closure + send" in `sendAwaitingReply`: without it a send
         * racing this could push a closure AFTER the drain that will never
         * be answered either. The drained closures are then INVOKED outside
         * the lock — they call `invoke.reject(...)` (foreign code, into
         * Tauri's IPC layer) and must not run while this client holds a lock
         * that every sender needs.
         */
        override fun onServiceDisconnected(name: ComponentName?) {
            val orphaned = mutableListOf<(Message) -> Unit>()
            synchronized(sendLock) {
                outgoingMessenger = null
                bindLatch = CountDownLatch(1)
                while (true) {
                    val pending = pendingReplies.poll() ?: break
                    orphaned.add(pending)
                }
            }
            if (orphaned.isEmpty()) return
            for (onReply in orphaned) {
                val synthetic = Message.obtain(null, DownloadIpcProtocol.EVT_COMMAND_ERROR).apply {
                    data = Bundle().apply {
                        putString(
                            DownloadIpcProtocol.KEY_ERROR_MESSAGE,
                            "the download engine process stopped before it replied; retry once it reconnects",
                        )
                    }
                }
                try {
                    onReply(synthetic)
                } catch (e: Exception) {
                    // One caller's rejection handler throwing must not strand
                    // the rest of the drained queue.
                }
            }
        }
    }

    init {
        val intent = Intent("app.pidroid.plugins.downloader.BIND_ENGINE").apply { setPackage(ctx.packageName) }
        // The Executor overload (API 29+) delivers onServiceConnected/
        // onServiceDisconnected on [ipcThread] instead of the main thread —
        // see [ipcThread] for why that is required, not just nice to have.
        ctx.bindService(intent, Context.BIND_AUTO_CREATE, ipcExecutor, connection)
    }

    override fun onDestroy(activity: AppCompatActivity) {
        try {
            ctx.unbindService(connection)
        } catch (e: IllegalArgumentException) {
            // Already unbound — fine.
        }
        // Stop the inbound-IPC thread (see [ipcThread]); quitSafely lets any
        // already-queued reply/event drain first.
        ipcThread.quitSafely()
        // Same for the command thread (see [cmdThread]).
        cmdThread.quitSafely()
    }

    @Command
    fun startDownload(invoke: Invoke) {
        val args = invoke.parseArgs(StartDownloadArgs::class.java)
        cmdHandler.post {
            val data = Bundle().apply {
                putString(DownloadIpcProtocol.KEY_URL, args.url)
                putString(DownloadIpcProtocol.KEY_RELATIVE_PATH, args.relativePath)
                args.headers?.let { h -> putBundle(DownloadIpcProtocol.KEY_HEADERS, Bundle().apply { h.forEach { (k, v) -> putString(k, v) } }) }
                putBoolean(DownloadIpcProtocol.KEY_ALLOW_METERED, args.allowMetered ?: false)
                args.title?.let { putString(DownloadIpcProtocol.KEY_TITLE, it) }
                args.description?.let { putString(DownloadIpcProtocol.KEY_DESCRIPTION, it) }
            }
            sendCommandAwaitingResult(DownloadIpcProtocol.CMD_START_DOWNLOAD, data, invoke) { downloadId ->
                registerChannel(downloadId, args.onEvent)
                invoke.resolve(JSObject().put("downloadId", downloadId))
            }
        }
    }

    @Command
    fun watchDownload(invoke: Invoke) {
        val args = invoke.parseArgs(WatchDownloadArgs::class.java)
        registerChannel(args.downloadId, args.onEvent)
        invoke.resolve()
    }

    @Command
    fun forceResume(invoke: Invoke) {
        val args = invoke.parseArgs(ForceResumeArgs::class.java)
        cmdHandler.post {
            val data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) }
            sendCommandAwaitingResult(DownloadIpcProtocol.CMD_FORCE_RESUME, data, invoke) { downloadId ->
                registerChannel(downloadId, args.onEvent)
                invoke.resolve(JSObject().put("downloadId", downloadId))
            }
        }
    }

    @Command
    fun forceRestart(invoke: Invoke) {
        val args = invoke.parseArgs(ForceRestartArgs::class.java)
        cmdHandler.post {
            val data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) }
            sendCommandAwaitingResult(DownloadIpcProtocol.CMD_FORCE_RESTART, data, invoke) { downloadId ->
                registerChannel(downloadId, args.onEvent)
                invoke.resolve(JSObject().put("downloadId", downloadId))
            }
        }
    }

    @Command
    fun pauseDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        cmdHandler.post {
            // Unlike cancelDownload/removeDownload, do NOT remove the
            // channel from `channels` — a paused download is still a live,
            // watchable download (just not currently transferring), so
            // future EVT_DOWNLOAD_EVENT broadcasts for it (e.g. the
            // "paused" status transition itself, or a later resume) must
            // keep reaching this caller's Channel.
            sendFireAndForget(DownloadIpcProtocol.CMD_PAUSE_DOWNLOAD, Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) })
            invoke.resolve()
        }
    }

    @Command
    fun unpauseDownload(invoke: Invoke) {
        val args = invoke.parseArgs(UnpauseDownloadArgs::class.java)
        cmdHandler.post {
            val data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) }
            sendCommandAwaitingResult(DownloadIpcProtocol.CMD_UNPAUSE_DOWNLOAD, data, invoke) { downloadId ->
                registerChannel(downloadId, args.onEvent)
                invoke.resolve(JSObject().put("downloadId", downloadId))
            }
        }
    }

    /**
     * Whole-branch review finding I5: every failure path here used to
     * `resolveObject(emptyList())`, which is indistinguishable from an
     * authoritative "this device has no downloads". `LocalModelSection.tsx`'s
     * `boot()` treats the resolved list as authoritative and calls
     * `clearActiveDownloadId(...)` for any slot whose persisted downloadId
     * isn't in it — so a merely TRANSIENT not-bound/timeout window (the
     * `:downloader` process respawning, a slow first bind) permanently
     * destroyed the reattachment mapping for a download that was in fact
     * still running. Every "we don't actually know" outcome now rejects
     * instead, which the TS caller already handles non-destructively (it
     * catches, marks the section unsupported with the error text, and
     * touches no persisted mapping). Only a real EVT_SNAPSHOT reply
     * resolves.
     */
    @Command
    fun listDownloads(invoke: Invoke) {
        // Uses the same snapshot path init()/onServiceConnected uses —
        // request fresh and wait briefly rather than caching, so a caller
        // always sees current state.
        //
        // Task 13: the whole body (including awaitBind() and the snapshot
        // latch wait) runs on [cmdThread], never the main thread — blocking
        // the main thread here is what used to risk an ANR and is what
        // capped awaitBind's tolerance for a cold post-kill/relaunch rebind
        // at 2s. The snapshot latch itself stays at 2s (the EVT_SNAPSHOT
        // reply is fast once actually bound); it's `awaitBind`'s timeout
        // that needed raising, and only moving off the main thread made
        // that safe.
        cmdHandler.post {
            awaitBind()
            val latch = CountDownLatch(1)
            var result: List<DownloadEntryPayload>? = null
            var errorMessage: String? = null
            val sent = sendAwaitingReply(DownloadIpcProtocol.CMD_REQUEST_SNAPSHOT, null) { msg ->
                // EVT_COMMAND_ERROR (sendSnapshot() threw server-side, e.g. a
                // TransactionTooLargeException on a large history, or the
                // synthetic error onServiceDisconnected drains with) leaves
                // `result` null and rejects below — it says nothing about
                // which downloads exist.
                if (msg.what == DownloadIpcProtocol.EVT_SNAPSHOT) {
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
                } else {
                    errorMessage = msg.data?.getString(DownloadIpcProtocol.KEY_ERROR_MESSAGE)
                        ?: "the download engine could not produce a snapshot"
                }
                latch.countDown()
            }
            if (!sent) {
                invoke.reject("download engine service is not bound")
                return@post
            }
            if (!latch.await(2, TimeUnit.SECONDS)) {
                invoke.reject("timed out waiting for the download engine to list downloads")
                return@post
            }
            val entries = result
            if (entries == null) {
                invoke.reject(errorMessage ?: "the download engine could not produce a snapshot")
                return@post
            }
            invoke.resolveObject(entries)
        }
    }

    @Command
    fun cancelDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        cmdHandler.post {
            sendFireAndForget(DownloadIpcProtocol.CMD_CANCEL_DOWNLOAD, Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) })
            channels.remove(args.downloadId)
            invoke.resolve()
        }
    }

    @Command
    fun removeDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        cmdHandler.post {
            sendFireAndForget(DownloadIpcProtocol.CMD_REMOVE_DOWNLOAD, Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) })
            channels.remove(args.downloadId)
            invoke.resolve()
        }
    }

    @Command
    fun getDownloadsRoot(invoke: Invoke) {
        invoke.resolve(JSObject().put("path", File(ctx.getExternalFilesDir(null), "downloads").absolutePath))
    }

    @Command
    fun sweepOrphanedFiles(invoke: Invoke) {
        val args = invoke.parseArgs(SweepOrphanedFilesArgs::class.java)
        cmdHandler.post {
            val data = Bundle().apply {
                putString(DownloadIpcProtocol.KEY_SWEEP_DIR, args.relativeDir)
                putStringArray(DownloadIpcProtocol.KEY_KEEP_PATHS, args.keepPaths.toTypedArray())
            }
            // The reply's downloadId slot carries the deleted-file count here
            // (this command has no downloadId) — see CMD_SWEEP_ORPHANED_FILES.
            sendCommandAwaitingResult(DownloadIpcProtocol.CMD_SWEEP_ORPHANED_FILES, data, invoke) { deletedCount ->
                invoke.resolve(JSObject().put("deleted", deletedCount))
            }
        }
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
     * added afterward. `sendAwaitingReply`'s `sendLock` already makes this
     * call's send globally ordered relative to every other sender
     * (including @Command dispatch on a different thread — see
     * `pendingReplies`' doc comment), so this specific race can no longer
     * happen by construction; `staleCandidates` is kept anyway as cheap
     * defense-in-depth against ever silently dropping a live,
     * actively-downloading Channel's future events, in case that ordering
     * assumption is ever violated (e.g. a future refactor of
     * `sendAwaitingReply`).
     *
     * On an EVT_COMMAND_ERROR reply (sendSnapshot() threw server-side —
     * see `pendingReplies`' doc comment for why this command family can
     * receive that reply type too), reconciliation is skipped entirely for
     * this round rather than pruning based on incomplete data — a later
     * reconnect or `listDownloads()` call gets another chance.
     */
    private fun requestSnapshot() {
        val staleCandidates = channels.keys.toSet()
        sendAwaitingReply(DownloadIpcProtocol.CMD_REQUEST_SNAPSHOT, null) { msg ->
            if (msg.what == DownloadIpcProtocol.EVT_SNAPSHOT) {
                val entries = msg.data.getParcelableArrayList<Bundle>(DownloadIpcProtocol.KEY_ENTRIES) ?: arrayListOf()
                val liveIds = entries.mapTo(mutableSetOf()) { it.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID) }
                channels.keys.removeAll(staleCandidates - liveIds)
            }
        }
    }

    /**
     * Blocks the CALLING thread until bound (or the timeout elapses). Only
     * ever called from [cmdThread] (see its doc comment) — never the main
     * thread — which is what makes this 10s timeout safe: it tolerates a
     * genuinely COLD `:downloader` process start after a kill/whole-app
     * relaunch, not just the ~hundreds-of-ms warm rebind the previous 2s
     * value assumed. Blocking the main thread this long would risk an ANR;
     * blocking [cmdThread] this long costs nothing but that thread's own
     * queue depth.
     */
    private fun awaitBind() {
        bindLatch.await(10, TimeUnit.SECONDS)
    }

    /** Cancel/remove don't wait for a reply before resolving `invoke` — but
     * per `pendingReplies`' doc comment (fix round 2), they still MUST hold
     * their place in the global reply queue via `sendAwaitingReply`, or a
     * later reply for one of these commands would be misrouted to whatever
     * unrelated call is next in line.
     *
     * The closure below deliberately ignores `msg` entirely rather than
     * branching on `msg.what` — it must consume WHICHEVER reply arrives,
     * silently, since this command's caller already resolved without
     * waiting for one. This includes the success case (EVT_COMMAND_RESULT,
     * carrying the same downloadId back — see DownloadEngineBindService's
     * fix round 3, which made CMD_CANCEL_DOWNLOAD/CMD_REMOVE_DOWNLOAD reply
     * on success too, not just failure) as well as the failure case
     * (EVT_COMMAND_ERROR — e.g. a cancel/remove for a download the engine
     * process already lost, which has nothing left to cancel anyway). A
     * closure here that only handled EVT_COMMAND_ERROR and silently did
     * nothing for any OTHER type would have been just as broken as not
     * pushing a closure at all: `pendingReplies.poll()?.invoke(msg)` in
     * `incomingHandler` still consumes the queue entry regardless of what
     * the closure's body does with it, so "ignore unconditionally" and
     * "explicitly ignore every known type" are equivalent here — the
     * important thing is only that it's ONE closure per send, always
     * popped by exactly the one reply that command generates. */
    private fun sendFireAndForget(what: Int, data: Bundle) {
        awaitBind()
        sendAwaitingReply(what, data) { _ -> }
    }

    private fun sendCommandAwaitingResult(what: Int, data: Bundle, invoke: Invoke, onResult: (Long) -> Unit) {
        awaitBind()
        val sent = sendAwaitingReply(what, data) { msg ->
            when (msg.what) {
                DownloadIpcProtocol.EVT_COMMAND_RESULT -> onResult(msg.data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID))
                DownloadIpcProtocol.EVT_COMMAND_ERROR -> invoke.reject(msg.data.getString(DownloadIpcProtocol.KEY_ERROR_MESSAGE) ?: "unknown error")
            }
        }
        if (!sent) invoke.reject("download engine service is not bound")
    }

    /**
     * The single send path for every message that expects any reply.
     * Pushes [onReply] into `pendingReplies` and sends [what]/[data] (with
     * `replyTo = incomingMessenger`) as one atomic unit under `sendLock` —
     * see `pendingReplies`' doc comment for why that atomicity, across
     * every caller and every thread, is what keeps the queue's FIFO order
     * a valid stand-in for a real correlation id. [data] may be null for a
     * bodyless command (CMD_REQUEST_SNAPSHOT).
     *
     * [onReply] must be able to handle whichever reply type actually shows
     * up — EVT_COMMAND_RESULT, EVT_COMMAND_ERROR, or EVT_SNAPSHOT, since
     * DownloadIpcProtocol does not scope EVT_COMMAND_ERROR to any one
     * command family (see `pendingReplies`' doc comment).
     *
     * Returns false, without ever invoking [onReply] or leaving an entry
     * in `pendingReplies`, if not currently bound or if the send itself
     * throws `RemoteException`; callers own their own not-bound/failure
     * handling in that case.
     */
    private fun sendAwaitingReply(what: Int, data: Bundle?, onReply: (Message) -> Unit): Boolean {
        val messenger = outgoingMessenger ?: return false
        synchronized(sendLock) {
            pendingReplies.add(onReply)
            val msg = Message.obtain(null, what).apply {
                if (data != null) this.data = data
                replyTo = incomingMessenger
            }
            try {
                messenger.send(msg)
            } catch (e: RemoteException) {
                pendingReplies.remove(onReply) // never sent — it will never be answered now
                return false
            }
        }
        return true
    }

    /**
     * Registers [onEvent] for [downloadId] and immediately delivers any
     * events that arrived before this call — see [bufferedEvents]'s doc
     * comment (Task 12) for why that can happen. Called from all four
     * registration sites (startDownload/forceResume/forceRestart's reply
     * closures, watchDownload) instead of writing `channels` directly.
     */
    private fun registerChannel(downloadId: Long, onEvent: Channel) {
        val pending: List<DownloadEventPayload>
        synchronized(channelLock) {
            channels[downloadId] = onEvent
            pending = bufferedEvents.remove(downloadId)?.toList() ?: emptyList()
        }
        for (payload in pending) {
            onEvent.sendObject(payload)
            if (payload.status == "complete" || payload.status == "failed") {
                synchronized(channelLock) { channels.remove(downloadId) }
            }
        }
    }

    private fun handleEvent(msg: Message) {
        val data = msg.data
        val downloadId = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
        val status = data.getString(DownloadIpcProtocol.KEY_STATUS)!!
        val payload = DownloadEventPayload(
            downloadId = downloadId,
            status = status,
            bytesDownloaded = data.getLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED),
            totalBytes = data.getLong(DownloadIpcProtocol.KEY_TOTAL_BYTES),
            reason = data.getString(DownloadIpcProtocol.KEY_REASON),
            absolutePath = data.getString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH),
        )
        // Under channelLock: either the channel is already registered (send
        // directly, no buffering) or it isn't yet (buffer, channel == null
        // below) -- registerChannel's own lock use makes these two outcomes
        // mutually exclusive and exactly-once (see Task 12's doc comment on
        // `bufferedEvents`).
        val channel = synchronized(channelLock) {
            val existing = channels[downloadId]
            if (existing == null) {
                val q = bufferedEvents.getOrPut(downloadId) { ArrayDeque() }
                q.addLast(payload)
                while (q.size > MAX_BUFFERED_EVENTS_PER_ID) q.removeFirst()
                while (bufferedEvents.size > MAX_BUFFERED_IDS) {
                    bufferedEvents.remove(bufferedEvents.keys.first())
                }
            }
            existing
        }
        if (channel == null) return
        channel.sendObject(payload)
        if (status == "complete" || status == "failed") {
            synchronized(channelLock) { channels.remove(downloadId) }
        }
    }
}
