package app.pidroid.debug

import android.os.IBinder
import android.os.RemoteException
import app.pidroid.runtime.IRuntime
import app.pidroid.runtime.RuntimeClient
import java.util.concurrent.ConcurrentHashMap

/**
 * Debug build only (Phase 4 Task 11): the self-tests' evidence about `RuntimeClient`'s children,
 * fed by `DebugHooks.runtimeSpawned` / `runtimeKilled`. The release build keeps none of it.
 */
object RuntimeEvidence {
    /** Each bound child's own pid report and binder, by handle. */
    private val bound = ConcurrentHashMap<Int, Pair<Int, IRuntime>>()

    /** Kind 1 children still bound, by handle (for [runtimeMemoryKb]). */
    private val runtimes = ConcurrentHashMap<Int, IRuntime>()

    /**
     * The binders of the last [KILLED_KEPT] killed children, by their self-reported pid: the
     * self-tests' evidence that the process is gone (`pingBinder` fails once it died).
     */
    private val killed = java.util.ArrayDeque<Pair<Int, IBinder>>()
    private const val KILLED_KEPT = 8

    fun spawned(handle: Int, kind: Int, pid: Int, service: IRuntime) {
        bound[handle] = pid to service
        if (kind == RuntimeClient.KIND_RUNTIME) runtimes[handle] = service
    }

    fun killed(handle: Int) {
        runtimes.remove(handle)
        val (pid, service) = bound.remove(handle) ?: return
        synchronized(killed) {
            killed.addLast(pid to service.asBinder())
            while (killed.size > KILLED_KEPT) killed.removeFirst()
        }
    }

    /**
     * Whether the process of the killed child that reported [pid] still answers a binder ping;
     * null when no recent kill had that pid.
     */
    fun killedChildAlive(pid: Int): Boolean? =
        synchronized(killed) { killed.lastOrNull { it.first == pid }?.second }?.pingBinder()

    /** The pids the bound agent-runtime children reported whose processes still answer. */
    fun runtimePids(): Set<Int> =
        runtimes.keys.mapNotNull { bound[it] }.filter { it.second.asBinder().pingBinder() }.map { it.first }.toSet()

    /**
     * The newest bound runtime child's own PSS in KiB ([IRuntime.memory], self-reported, for the
     * perf record only), or -1 when none is bound or it does not answer.
     */
    fun runtimeMemoryKb(): Long {
        val newest = runtimes.keys.maxOrNull() ?: return -1
        return try {
            runtimes[newest]?.memory() ?: -1
        } catch (e: RemoteException) {
            -1
        }
    }

    /**
     * The perf record (M4, `HostBridge.runtimeMemory`): `[child, main]` PSS in KiB. The child's is
     * [runtimeMemoryKb] (hostile, -1 when none); the main process's is `Debug.getMemoryInfo`'s total.
     */
    fun memory(): LongArray {
        val main = android.os.Debug.MemoryInfo().also { android.os.Debug.getMemoryInfo(it) }
        return longArrayOf(runtimeMemoryKb(), main.totalPss.toLong())
    }
}
