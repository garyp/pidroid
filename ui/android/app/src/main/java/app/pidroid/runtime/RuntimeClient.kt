package app.pidroid.runtime

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.RemoteException
import android.util.Log
import java.io.Closeable
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * The app side of the JS runtime's isolated process (Phase 4): one [RuntimeService] process per
 * [instance] name, bound with `Context.bindIsolatedService` (API 29) as
 * [app.pidroid.codemode.CodemodeClient] binds codemode's, but with [BIND_FLAGS], **without**
 * `BIND_NOT_PERCEPTIBLE` (Phase 4 Decision 2): the runtime runs the agent's turns, so it must keep
 * the importance of the foreground `AgentService` that holds them, not fall below perceptible
 * like a codemode script. `Context.BIND_NOT_FOREGROUND`'s documentation states the default: a
 * bound service is "raised to at least the same memory priority as the client (so that its
 * process will not be killable in any situation where the client is not killable)". Task 1's
 * self-test `runtime_child_importance` (suite `splitprobe`) measures that on the emulator (M5).
 *
 * Task 7: [spawn] binds a fresh process per child (an extension test job), serves it over two
 * pipes ([IRuntime.serve]) and hands Rust the core's ends; [kill] unbinds it. Task 11: the
 * agent's runtime is such a child too (kind 1), one per runtime generation.
 *
 * [Bound.close] unbinds; the system then kills the isolated process (AOSP `OomAdjuster`:
 * "isolated not needed").
 */
object RuntimeClient {
    private const val TAG = "PidroidRuntime"

    /** The runtime's bind flags (Decision 2): no `BIND_NOT_PERCEPTIBLE`. */
    const val BIND_FLAGS = Context.BIND_AUTO_CREATE

    /** How long [bind] waits for the service to connect. */
    const val BIND_TIMEOUT_MS = 10_000L

    private val callbacks = Executors.newSingleThreadExecutor { Thread(it, "runtime-binding") }
    private val instances = AtomicInteger()
    private val spawned = ConcurrentHashMap<Int, Bound>()

    /** Kind 1 children still bound, by handle (for [runtimeMemoryKb]). */
    private val runtimes = ConcurrentHashMap<Int, IRuntime>()

    /**
     * The binders of the last [KILLED_KEPT] children [kill] unbound, by their self-reported pid:
     * the self-tests' evidence that the process is gone (`pingBinder` fails once it died).
     */
    private val killed = java.util.ArrayDeque<Pair<Int, IBinder>>()
    private const val KILLED_KEPT = 8

    /** Kind 1: the agent's runtime (Rust's `ChildKind::Runtime`). */
    const val KIND_RUNTIME = 1

    /**
     * A fresh [RuntimeService] process serving one child of [kind] (0: a sandbox job, Rust's
     * `ChildKind::Sandbox`; 1: the agent's runtime, `ChildKind::Runtime`, one per runtime
     * generation), bound under a new instance name (`sandbox_<n>` or `runtime_<n>`) with [BIND_FLAGS]:
     * `[handle, readFd, writeFd, pid]`, where Rust (`jni/bridge.rs` `AndroidRuntimeSpawner`)
     * reads the child's frames from `readFd`, writes its own to `writeFd` and owns both. `pid` is
     * the child's own report ([IRuntime.probe], -1 when it is not a number): test evidence only,
     * nothing signals it. Blocks while the service binds (at most [BIND_TIMEOUT_MS]); throws when
     * it cannot start. [kill] unbinds it.
     */
    fun spawn(context: Context, kind: Int): IntArray {
        val handle = instances.incrementAndGet()
        // `bindIsolatedService` accepts only `[a-zA-Z0-9_.]+` (AOSP ActivityManagerService).
        val bound = bind(context, if (kind == KIND_RUNTIME) "runtime_$handle" else "sandbox_$handle")
        spawned[handle] = bound
        try {
            val pid = bound.service.probe().substringBefore(' ').toIntOrNull() ?: -1
            bound.pid = pid
            val (inRead, inWrite) = ParcelFileDescriptor.createPipe()
            val (outRead, outWrite) = ParcelFileDescriptor.createPipe()
            try {
                // The service detaches its own copies; this process's copies close here.
                inRead.use { input -> outWrite.use { output -> bound.service.serve(input, output, kind) } }
            } catch (e: Throwable) {
                inWrite.close()
                outRead.close()
                throw e
            }
            if (kind == KIND_RUNTIME) runtimes[handle] = bound.service
            return intArrayOf(handle, outRead.detachFd(), inWrite.detachFd(), pid)
        } catch (e: Throwable) {
            kill(handle)
            throw e
        }
    }

    /**
     * Unbinds [handle]'s service, if still bound; the system then kills its process. Safe on any
     * thread, the core's own included: it takes no lock another thread holds while waiting, and
     * `unbindService` is one binder call to the system (the binding's callbacks run on
     * [callbacks], never the main looper).
     */
    fun kill(handle: Int) {
        runtimes.remove(handle)
        val bound = spawned.remove(handle) ?: return
        synchronized(killed) {
            killed.addLast(bound.pid to bound.service.asBinder())
            while (killed.size > KILLED_KEPT) killed.removeFirst()
        }
        bound.close()
    }

    /**
     * Self-test evidence: whether the process of the killed child that reported [pid] still
     * answers a binder ping; null when no recent kill had that pid.
     */
    fun killedChildAlive(pid: Int): Boolean? =
        synchronized(killed) { killed.lastOrNull { it.first == pid }?.second }?.pingBinder()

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

    /** A bound [RuntimeService] process; [close] unbinds it (once). [pid] is its own report. */
    class Bound(val service: IRuntime, private val unbind: () -> Unit) : Closeable {
        @Volatile
        var pid: Int = -1

        override fun close() = unbind()
    }

    private class Connection(val instance: String) : ServiceConnection {
        val service = CompletableFuture<IRuntime>()

        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            service.complete(IRuntime.Stub.asInterface(binder))
        }

        override fun onServiceDisconnected(name: ComponentName) = died("disconnected")

        override fun onBindingDied(name: ComponentName) = died("binding died")

        override fun onNullBinding(name: ComponentName) = died("null binding")

        private fun died(why: String) {
            Log.w(TAG, "$instance: $why")
            service.completeExceptionally(RemoteException("$instance: $why"))
        }
    }

    /**
     * Binds a [RuntimeService] process under [instance] (letters, digits, `_` and `.` only, as
     * `bindIsolatedService` requires) with [BIND_FLAGS], and blocks until it is connected (at
     * most [BIND_TIMEOUT_MS]); throws when it cannot start.
     */
    fun bind(context: Context, instance: String): Bound = bind(context, instance, BIND_FLAGS)

    /**
     * [bind] with other [flags]: only the self-test passes them (`runtime_child_importance`'s
     * `BIND_IMPORTANT` and `BIND_NOT_PERCEPTIBLE` comparisons). The app always binds [BIND_FLAGS].
     */
    fun bind(context: Context, instance: String, flags: Int): Bound {
        val app = context.applicationContext
        val conn = Connection(instance)
        val unbound = AtomicBoolean(false)
        val unbind = {
            if (unbound.compareAndSet(false, true)) {
                val t0 = System.nanoTime()
                try {
                    app.unbindService(conn)
                } catch (e: IllegalArgumentException) {
                    // Already unbound by the system.
                }
                Log.i(TAG, "unbound $instance on ${Thread.currentThread().name} in ${(System.nanoTime() - t0) / 1000} us")
            }
        }
        val intent = Intent(app, RuntimeService::class.java)
        try {
            check(app.bindIsolatedService(intent, flags, instance, callbacks, conn)) {
                "bindIsolatedService($instance) refused"
            }
            return Bound(conn.service.get(BIND_TIMEOUT_MS, TimeUnit.MILLISECONDS), unbind)
        } catch (e: Throwable) {
            unbind()
            throw e
        }
    }
}
