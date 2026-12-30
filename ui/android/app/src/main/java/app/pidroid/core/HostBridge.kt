package app.pidroid.core

import android.app.ActivityManager
import android.content.Context
import android.net.ConnectivityManager
import android.os.Looper
import app.pidroid.DebugHooks
import app.pidroid.anytype.AnytypeHost
import app.pidroid.anytype.AnytypeReply
import app.pidroid.anytype.LibraryAnytypePort
import app.pidroid.ResumedActivity
import app.pidroid.codemode.CodemodeClient
import app.pidroid.device.DeviceSources
import android.os.ParcelFileDescriptor
import app.pidroid.convert.ConvertClient
import app.pidroid.convert.ConvertReply
import app.pidroid.lifecycle.Waker
import app.pidroid.notify.AskNotifier
import app.pidroid.notify.AwakeNotifier
import app.pidroid.runtime.RuntimeClient
import app.pidroid.shared.SafArgs
import app.pidroid.shared.SafFs
import app.pidroid.shared.SafTrees
import app.pidroid.trusted.ProcessFacts
import app.pidroid.trusted.TrustedClient
import org.json.JSONArray
import org.json.JSONObject

/**
 * What Rust calls in Kotlin. There is no catch-all here: an exception propagates to Rust,
 * which clears it and turns it into an error (`jni/bridge.rs`).
 */
class HostBridge(context: Context) {
    val context: Context = context.applicationContext

    /** The Anytype bridge's host side (one per process: Rust holds the one `HostBridge`). */
    private val anytype = AnytypeHost(LibraryAnytypePort.Factory(this.context))

    init {
        ProcessFacts.install(this.context)
    }

    /**
     * A fresh isolated `TrustedService` process ([TrustedClient.spawn]):
     * `[handle, readFd, writeFd, pid]`; Rust owns both descriptors.
     */
    fun trustedSpawn(): IntArray = TrustedClient.spawn(context)

    /** Kills the trusted process [handle] by unbinding it ([TrustedClient.kill]). */
    fun trustedKill(handle: Int) {
        TrustedClient.kill(handle)
    }

    /** Android's facts about PiDroid's processes ([ProcessFacts.json]). */
    fun processFacts(): String = ProcessFacts.json(context)

    /** Wraps [plain] (the data key) under Keystore key [alias], creating that key if missing. */
    fun wrapKey(alias: String, plain: ByteArray): ByteArray = KeystoreWrapper.wrap(alias, plain)

    /**
     * Unwraps [wrapped] under Keystore key [alias]; never creates a key. Rust zeroes the
     * returned array (the cipher's own output) as soon as it has copied it.
     */
    fun unwrapKey(alias: String, wrapped: ByteArray): ByteArray =
        KeystoreWrapper.unwrap(alias, wrapped)

    /** Carries out a wake plan ([Waker.apply]); -1 is "none". Called on every change and tick. */
    fun applyWake(service: Boolean, wakelockMs: Long, alarmAtMs: Long) {
        Waker.apply(context, service, wakelockMs, alarmAtMs)
    }

    /**
     * Whether the phone has an active network. Not whether it reaches the internet: a model on
     * the local network needs none.
     */
    fun isOnline(): Boolean =
        context.getSystemService(ConnectivityManager::class.java).activeNetwork != null

    /** While a boot is unsettled: keeps an alarm armed by [atMs] ([Waker.backstop]). */
    fun backstopAlarm(atMs: Long) {
        Waker.backstop(context, atMs)
    }

    /**
     * What waits for the user changed: [json] is an array of alerts (Rust's `waker::Alert`; empty
     * cancels every one of their notifications). Called with Rust's Inbox lock held:
     * [AskNotifier.show] only stores it and returns.
     */
    fun showAsks(json: String) {
        AskNotifier.show(context, json)
    }

    /**
     * The awake cap paused background work ([paused] true: post the notification with
     * **Keep going**) or the pause cleared (remove it) ([AwakeNotifier.show]).
     */
    fun awakePaused(paused: Boolean) {
        AwakeNotifier.show(context, paused)
    }

    /** The `/shared` trees' names, a JSON array ([SafTrees.all]). */
    fun safTrees(): String = JSONArray(SafTrees.all(context).keys.toList()).toString()

    /**
     * One `/shared` operation, already authorized by Rust: [op]
     * (`stat|list|open|prepare|fill|mkdir|remove`) on [tree], [argsJson] `{"rel":[…],"recursive"?:b}`,
     * [fd] the content of a `fill` ([SafFs.call]).
     */
    fun safCall(op: String, tree: String, argsJson: String, fd: Int): SafResult =
        SafFs.call(context, op, tree, SafArgs.parse(argsJson), fd)

    /**
     * Untrusted content conversion (HTML to text, image prepare) in the isolated
     * `ConvertService` process ([ConvertClient]): op [op] with [params] on [input], at most
     * [readLimit] bytes of output within [timeoutMs]. Blocks (Rust calls from a blocking thread).
     */
    fun convert(op: Int, params: LongArray, input: ByteArray, readLimit: Int, timeoutMs: Long): ConvertReply =
        ConvertClient.convert(context, op, params, input, readLimit, timeoutMs)

    /**
     * The bytes of memory a build may take now: what is available less the level at which
     * Android starts killing processes ([ActivityManager.MemoryInfo]).
     */
    fun freeMemory(): Long {
        val info = ActivityManager.MemoryInfo()
        context.getSystemService(ActivityManager::class.java).getMemoryInfo(info)
        return (info.availMem - info.threshold).coerceAtLeast(0)
    }

    /**
     * A streamed conversion in a `ConvertService` process of its own ([ConvertClient.stream]) of
     * what the pipe [inputFd] gives, which this call takes: `[handle, readFd]`; Rust owns the
     * output's descriptor and ends the stream with [convertStreamClose]. Blocks while the
     * service binds.
     */
    fun convertStream(op: Int, params: LongArray, inputFd: Int): IntArray =
        ParcelFileDescriptor.adoptFd(inputFd).use { input ->
            val stream = ConvertClient.stream(context, op, params, input)
            intArrayOf(stream.handle, stream.output.detachFd())
        }

    /** Kills the streamed conversion [handle] by unbinding it ([ConvertClient.streamClose]). */
    fun convertStreamClose(handle: Int) {
        ConvertClient.streamClose(handle)
    }

    /**
     * A fresh isolated `CodemodeService` process for one codemode script ([CodemodeClient.spawn]):
     * `[handle, readFd, writeFd]`; Rust owns both descriptors. Blocks while the service binds.
     */
    fun codemodeSpawn(): IntArray = CodemodeClient.spawn(context)

    /** Kills the codemode process [handle] by unbinding it ([CodemodeClient.kill]). */
    fun codemodeKill(handle: Int) {
        CodemodeClient.kill(handle)
    }

    /**
     * A fresh isolated `RuntimeService` process serving one child of [kind] (Phase 4 Task 7,
     * [RuntimeClient.spawn]): `[handle, readFd, writeFd, pid]`; Rust owns both descriptors, and
     * the pid is the child's own report. Blocks while the service binds.
     */
    fun runtimeSpawn(kind: Int): IntArray = RuntimeClient.spawn(context, kind)

    /** Kills the runtime process [handle] by unbinding it ([RuntimeClient.kill]). */
    fun runtimeKill(handle: Int) {
        RuntimeClient.kill(handle)
    }

    /**
     * The split's perf record (Phase 4 Task 11, M4; only the debug build's `turnTimes` op calls
     * it): `[child, main]` PSS in KiB from [DebugHooks.runtimeMemory]; null in the release build,
     * which keeps no such evidence.
     */
    fun runtimeMemory(): LongArray? = DebugHooks.runtimeMemory()

    /**
     * Op [op] of the declared device source [source] (`core/.../device/decl.rs`), which Rust
     * validated and authorized, with [argsJson] (no `op`; a file is `{realPath, mime, name}`).
     * [DeviceSources.call] checks the source's Android permission and runs its handler; a share
     * becomes a notification unless an activity is resumed ([ResumedActivity]). Returns the op's
     * result or `{"error":"permission"}`, `{"error":"unsupported"}` or `{"error": text}`.
     */
    fun deviceCall(source: String, op: String, argsJson: String): String =
        DeviceSources.call(context, source, op, JSONObject(argsJson), ResumedActivity.any()).toString()

    /**
     * The installed Anytype bridge apps for [pinsJson], a JSON array of the certificate pins Rust
     * trusts ([AnytypeHost.find]): `{"trusted":[{"package","pin"}],"untrusted":["<package>"]}`.
     */
    fun anytypeFind(pinsJson: String): String {
        val arr = JSONArray(pinsJson)
        val found = anytype.find((0 until arr.length()).map { arr.getString(it) })
        val trusted = JSONArray()
        for (t in found.trusted) trusted.put(JSONObject().put("package", t.pkg).put("pin", t.pin))
        return JSONObject()
            .put("trusted", trusted)
            .put("untrusted", JSONArray(found.untrusted))
            .toString()
    }

    /**
     * Binds Anytype package [pkg] (signed with [pin]) and asks it for its endpoint, within
     * [timeoutMs] ([AnytypeHost.connect]). Blocks: Rust calls it from a blocking thread, as
     * [convert]. Refused on the main thread, where the bridge client's own work runs
     * (preflight F7). The reply's key goes to Rust only; nothing here logs it.
     */
    fun anytypeConnect(pkg: String, pin: String, timeoutMs: Long): AnytypeReply {
        check(Looper.myLooper() !== Looper.getMainLooper()) { "anytypeConnect on the main thread" }
        return anytype.connect(pkg, pin, timeoutMs)
    }

    /** Unbinds Anytype package [pkg] and stops its death watch ([AnytypeHost.close]). */
    fun anytypeClose(pkg: String) {
        anytype.close(pkg)
    }
}

/**
 * A [HostBridge.safCall] reply, read by Rust: [json] `{"ok":true,"value":…}` or
 * `{"ok":false,"code":"<FileErrorCode>","message":…}`; [fd] a detached descriptor, now Rust's, or [NO_FD].
 */
class SafResult(@JvmField val json: String, @JvmField val fd: Int) {
    companion object {
        const val NO_FD = -1
    }
}
