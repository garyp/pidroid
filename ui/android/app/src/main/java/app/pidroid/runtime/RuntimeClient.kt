package app.pidroid.runtime

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.IBinder
import android.os.RemoteException
import android.util.Log
import java.io.Closeable
import java.util.concurrent.CompletableFuture
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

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

    /** A bound [RuntimeService] process; [close] unbinds it (once). */
    class Bound(val service: IRuntime, private val unbind: () -> Unit) : Closeable {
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
                Log.i(TAG, "unbinding $instance")
                try {
                    app.unbindService(conn)
                } catch (e: IllegalArgumentException) {
                    // Already unbound by the system.
                }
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
