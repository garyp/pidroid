package app.pidroid.trusted

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.RemoteException
import android.util.Log
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/**
 * The app side of [TrustedService]. The binding is as the agent runtime's, without
 * `BIND_NOT_PERCEPTIBLE`: the process is to have the app's own importance. The core
 * (`trusted_supervisor`) decides when to bind and unbind.
 */
object TrustedClient {
    private const val TAG = "PidroidTrusted"

    /** How long [spawn] waits for the service to connect. */
    private const val BIND_TIMEOUT_MS = 10_000L

    private class Connection(val instance: String) : ServiceConnection {
        val service = CompletableFuture<ITrusted>()

        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            ProcessFacts.watch(binder)
            service.complete(ITrusted.Stub.asInterface(binder))
        }

        override fun onServiceDisconnected(name: ComponentName) = died("disconnected")

        override fun onBindingDied(name: ComponentName) = died("binding died")

        override fun onNullBinding(name: ComponentName) = died("null binding")

        private fun died(why: String) {
            Log.w(TAG, "$instance: $why")
            service.completeExceptionally(RemoteException("$instance: $why"))
        }
    }

    private val callbacks = Executors.newSingleThreadExecutor { Thread(it, "trusted-binding") }
    private val instances = AtomicInteger()
    private val bound = ConcurrentHashMap<Int, Pair<Context, Connection>>()

    /**
     * A fresh [TrustedService] process: `[handle, readFd, writeFd, pid]`, where Rust reads the
     * process's frames from `readFd`, writes its own to `writeFd` and owns both. Blocks while the
     * service binds; throws when it cannot start.
     */
    fun spawn(context: Context): IntArray {
        val app = context.applicationContext
        val handle = instances.incrementAndGet()
        val connection = Connection("trusted_$handle")
        bound[handle] = app to connection
        try {
            val intent = Intent(app, TrustedService::class.java)
            check(app.bindIsolatedService(intent, Context.BIND_AUTO_CREATE, connection.instance, callbacks, connection)) {
                "bindIsolatedService(${connection.instance}) refused"
            }
            val service = connection.service.get(BIND_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            val pid = service.probe()
            val (inRead, inWrite) = ParcelFileDescriptor.createPipe()
            val (outRead, outWrite) = ParcelFileDescriptor.createPipe()
            try {
                inRead.use { input -> outWrite.use { output -> service.serve(input, output) } }
            } catch (e: Throwable) {
                inWrite.close()
                outRead.close()
                throw e
            }
            return intArrayOf(handle, outRead.detachFd(), inWrite.detachFd(), pid)
        } catch (e: Throwable) {
            kill(handle)
            throw e
        }
    }

    /** Unbinds [handle]'s service, if still bound; the system then kills its process. */
    fun kill(handle: Int) {
        val (app, connection) = bound.remove(handle) ?: return
        try {
            app.unbindService(connection)
        } catch (e: IllegalArgumentException) {
            // Never bound, or already unbound by the system.
        }
    }
}
