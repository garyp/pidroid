package app.pidroid.codemode

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.RemoteException
import android.os.SystemClock
import android.util.Log
import app.pidroid.trusted.ProcessFacts
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/**
 * The app side of codemode's child processes (plan 2c Task 1b): one [CodemodeService] process per
 * script, bound with `Context.bindIsolatedService` (API 29) under a new instance name each time
 * (`codemode<n>`: `bindIsolatedService` accepts only letters, digits, `_` and `.`, as
 * `app.pidroid.convert.ConvertClient`'s `convert<n>`), so no script ever reaches another's process. [spawn] hands Rust (`jni/bridge.rs`
 * `AndroidCodemodeSpawner`) the two pipe ends as raw descriptors; [kill] unbinds, and the system
 * then kills the isolated process (AOSP `OomAdjuster`: "isolated not needed", as
 * `app.pidroid.convert.ConvertClient`). A process that dies on its own is unbound too, so the
 * system does not restart it for nobody.
 *
 * Frames travel only through the pipes, never in a Parcel.
 */
object CodemodeClient {
    private const val TAG = "PidroidCodemode"

    /** How long [spawn] waits for the service to connect. */
    const val BIND_TIMEOUT_MS = 10_000L

    private class Binding(val handle: Int, val app: Context) : ServiceConnection {
        val service = CompletableFuture<ICodemode>()

        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            ProcessFacts.watch(binder)
            service.complete(ICodemode.Stub.asInterface(binder))
        }

        override fun onServiceDisconnected(name: ComponentName) = died("disconnected")

        override fun onBindingDied(name: ComponentName) = died("binding died")

        override fun onNullBinding(name: ComponentName) = died("null binding")

        private fun died(why: String) {
            service.completeExceptionally(RemoteException("codemode$handle: $why"))
            kill(handle, why)
        }
    }

    private val callbacks = Executors.newSingleThreadExecutor { Thread(it, "codemode-binding") }
    private val instances = AtomicInteger()
    private val bindings = ConcurrentHashMap<Int, Binding>()

    /** Measurements for the self-tests: the last spawn's bind and open, in ms. */
    @Volatile
    var lastSpawnMs = 0L
        private set

    /**
     * Starts a fresh [CodemodeService] process: `[handle, readFd, writeFd]`, where Rust reads the
     * child's frames from `readFd` and writes its own to `writeFd`, and owns both. Blocks until
     * the service is connected (at most [BIND_TIMEOUT_MS]); throws when it cannot start.
     */
    fun spawn(context: Context): IntArray {
        val started = SystemClock.uptimeMillis()
        val app = context.applicationContext
        val handle = instances.incrementAndGet()
        val b = Binding(handle, app)
        val intent = Intent(app, CodemodeService::class.java)
        // BIND_NOT_PERCEPTIBLE: below the app's importance, so the low-memory killer reclaims a
        // ballooning script before the app.
        val flags = Context.BIND_AUTO_CREATE or Context.BIND_NOT_PERCEPTIBLE
        bindings[handle] = b
        try {
            // A refusal or a throw (an instance name it rejects) still drops the entry.
            check(app.bindIsolatedService(intent, flags, "codemode$handle", callbacks, b)) {
                "bindIsolatedService(codemode$handle) refused"
            }
            val service = b.service.get(BIND_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            val (inRead, inWrite) = ParcelFileDescriptor.createPipe()
            val out = try {
                inRead.use { service.open(it) }
            } catch (e: Throwable) {
                inWrite.close()
                throw e
            } ?: run {
                inWrite.close()
                throw IllegalStateException("codemode$handle returned no pipe")
            }
            lastSpawnMs = SystemClock.uptimeMillis() - started
            return intArrayOf(handle, out.detachFd(), inWrite.detachFd())
        } catch (e: Throwable) {
            kill(handle, "spawn failed: $e")
            throw e
        }
    }

    /** Unbinds [handle]'s service, if still bound; the system then kills its process. */
    fun kill(handle: Int) = kill(handle, "killed")

    private fun kill(handle: Int, why: String) {
        val b = bindings.remove(handle) ?: return
        Log.i(TAG, "unbinding codemode$handle: $why")
        try {
            b.app.unbindService(b)
        } catch (e: IllegalArgumentException) {
            // Already unbound by the system.
        }
    }
}
