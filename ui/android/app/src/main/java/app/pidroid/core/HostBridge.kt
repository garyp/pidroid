package app.pidroid.core

import android.content.Context
import app.pidroid.ResumedActivity
import app.pidroid.codemode.CodemodeClient
import app.pidroid.device.DeviceProvider
import app.pidroid.convert.ConvertClient
import app.pidroid.convert.ConvertReply
import app.pidroid.lifecycle.Waker
import app.pidroid.notify.ApprovalNotifier
import app.pidroid.notify.AwakeNotifier
import app.pidroid.runtime.RuntimeClient
import app.pidroid.shared.SafArgs
import app.pidroid.shared.SafFs
import app.pidroid.shared.SafTrees
import org.json.JSONArray
import org.json.JSONObject

/**
 * What Rust calls in Kotlin. There is no catch-all here: an exception propagates to Rust,
 * which clears it and turns it into an error (`jni/bridge.rs`).
 */
class HostBridge(context: Context) {
    val context: Context = context.applicationContext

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

    /** While a boot is unsettled: keeps an alarm armed by [atMs] ([Waker.backstop]). */
    fun backstopAlarm(atMs: Long) {
        Waker.backstop(context, atMs)
    }

    /**
     * The pending approvals changed: [json]
     * `{"approvals":[{"id","tool","title","text","onceAllowed"}],"more":n}` (the oldest five,
     * Rust-written title and text, and how many more; empty cancels every approval
     * notification). Called with
     * Rust's Inbox lock held: [ApprovalNotifier.show] only stores it and returns.
     */
    fun showApprovals(json: String) {
        ApprovalNotifier.show(context, json)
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
     * One `/shared` operation, already authorized by Rust: [op] (`stat|list|read|write|mkdir|remove`)
     * on [tree], [argsJson] `{"rel":[…],"max"?:n,"recursive"?:b}`, [data] the bytes of a write.
     */
    fun safCall(op: String, tree: String, argsJson: String, data: ByteArray?): SafResult =
        SafFs.call(context, op, tree, SafArgs.parse(argsJson), data)

    /**
     * Untrusted content conversion (HTML to text, image prepare) in the isolated
     * `ConvertService` process ([ConvertClient]): op [op] with [params] on [input], at most
     * [readLimit] bytes of output within [timeoutMs]. Blocks (Rust calls from a blocking thread).
     */
    fun convert(op: Int, params: LongArray, input: ByteArray, readLimit: Int, timeoutMs: Long): ConvertReply =
        ConvertClient.convert(context, op, params, input, readLimit, timeoutMs)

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
     * The split's perf record (Phase 4 Task 11, M4; the debug build's `turnTimes` op):
     * `[child, main]` PSS in KiB. The child's is the newest runtime child's own report
     * ([RuntimeClient.runtimeMemoryKb], hostile, -1 when none); the main process's is
     * `Debug.getMemoryInfo`'s total.
     */
    fun runtimeMemory(): LongArray {
        val main = android.os.Debug.MemoryInfo().also { android.os.Debug.getMemoryInfo(it) }
        return longArrayOf(RuntimeClient.runtimeMemoryKb(), main.totalPss.toLong())
    }

    /**
     * A `pidroid:device` action Rust validated and authorized ([DeviceProvider.call]): [op]
     * `share` or `notify.post` with [argsJson]; a share becomes a notification unless an
     * activity is resumed ([ResumedActivity]). Returns `{"shown": …}` or `{"error": message}`.
     */
    fun deviceCall(op: String, argsJson: String): String =
        DeviceProvider.call(context, op, JSONObject(argsJson), ResumedActivity.any()).toString()
}

/**
 * A [HostBridge.safCall] reply, read by Rust: [json] `{"ok":true,"value":…}` or
 * `{"ok":false,"code":"<FileErrorCode>","message":…}`; [bytes] a read's content.
 */
class SafResult(@JvmField val json: String, @JvmField val bytes: ByteArray?)
