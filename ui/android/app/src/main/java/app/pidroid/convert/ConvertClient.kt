package app.pidroid.convert

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.os.RemoteException
import android.os.SystemClock
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import android.util.Log
import app.pidroid.trusted.ProcessFacts
import app.pidroid.DebugHooks
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock
import kotlin.concurrent.thread

/**
 * A [ConvertClient.convert] result, read by Rust (`jni/bridge.rs`): [status] [OK] with [bytes]
 * (the converter's wire format), or [TIMEOUT], [CRASHED] or [FAILED] with [message], or [BUSY]
 * (an earlier call held the converter until this one's deadline; it never started).
 */
class ConvertReply(@JvmField val status: Int, @JvmField val bytes: ByteArray?, @JvmField val message: String?) {
    companion object {
        const val OK = 0
        const val TIMEOUT = 1
        const val CRASHED = 2
        const val FAILED = 3
        const val BUSY = 4
    }
}

/**
 * The app side of the isolated converter (plan 1d Tasks 8b and 11b: HTML to text, image
 * prepare; a HEIF or AVIF is first decoded by the platform's media service, [PlatformImages]):
 * binds [ConvertService] with
 * `Context.bindIsolatedService` (API 29; each binding gets a new instance name, so a rebind never
 * reaches a process that is still being torn down), keeps that binding warm between calls and
 * drops it after [IDLE_UNBIND_MS] without one. The input goes to the service through a pipe
 * (`ParcelFileDescriptor.createPipe`), and the output comes back through the reliable pipe the
 * service returns (`createReliablePipe`: `checkError()` tells a clean end from a remote error or
 * crash); no content travels in a Parcel.
 *
 * At the deadline the client stops reading and unbinds: an isolated process with no service
 * left is killed by the system (AOSP `OomAdjuster`: "isolated not needed"), and the service's
 * own watchdog kills it a second later in any case. The next call binds a fresh instance. A
 * crash (the converter running out of memory included) is a dead remote: `onServiceDisconnected`,
 * a `DeadObjectException`, or `checkError()` reporting "Remote side is dead".
 *
 * Calls run one at a time; each blocks its caller (Rust calls from a blocking thread).
 */
object ConvertClient {
    private const val TAG = "PidroidConvert"

    /** The wire format's status bytes (`pidroid-convert-wire`): complete, cut. */
    private const val STATUS_COMPLETE: Byte = 0xFE.toByte()
    private const val STATUS_CUT: Byte = 0xFF.toByte()

    /** How long a streamed conversion's service may take to connect. */
    private const val BIND_TIMEOUT_MS = 10_000L

    /** How long a warm binding is kept without a call. */
    const val IDLE_UNBIND_MS = 60_000L

    /** A streamed conversion: [handle] ends it, [output] is the read end of its pipe. */
    class Stream(val handle: Int, val output: ParcelFileDescriptor)

    /** One binding to one service instance; [onDead] is told when its process is gone. */
    private class Binding(val instance: String, private val onDead: (Binding, String) -> Unit) : ServiceConnection {
        val service = CompletableFuture<IConvert>()

        @Volatile
        var dead = false

        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            ProcessFacts.watch(binder)
            service.complete(IConvert.Stub.asInterface(binder))
        }

        override fun onServiceDisconnected(name: ComponentName) = died("disconnected")

        override fun onBindingDied(name: ComponentName) = died("binding died")

        override fun onNullBinding(name: ComponentName) = died("null binding")

        private fun died(why: String) {
            dead = true
            service.completeExceptionally(RemoteException("$instance: $why"))
            onDead(this, why)
        }
    }

    private val lock = ReentrantLock()
    private val callbacks = Executors.newSingleThreadExecutor { Thread(it, "convert-binding") }
    private val main = Handler(Looper.getMainLooper())
    private var binding: Binding? = null
    private val instances = AtomicInteger()
    private lateinit var app: Context

    /** Measurements for the self-tests: the last call's bind wait (0 when warm), in ms. */
    @Volatile
    var lastBindMs = 0L
        private set

    /**
     * Runs on the main thread, so it never waits for the lock: a call holding it reposts this when
     * it ends.
     */
    private val idleUnbind = Runnable {
        if (lock.tryLock()) {
            try {
                unbind("idle")
            } finally {
                lock.unlock()
            }
        }
    }

    /**
     * A binding whose service died: with no call running, unbind it now, so the system does not
     * restart the killed process for nobody (a running call unbinds it itself). Never waits for
     * the lock (it runs on the callback thread).
     */
    private fun unbindDead(b: Binding, why: String) {
        if (lock.tryLock()) {
            try {
                if (binding === b) unbind("dead: $why")
            } finally {
                lock.unlock()
            }
        }
    }

    /**
     * Runs [op] with [params] on [input] in the isolated service: at most [readLimit] bytes of
     * output (wire format), within [timeoutMs] from this call's start, waiting for an earlier
     * call and binding included.
     */
    fun convert(context: Context, op: Int, params: LongArray, input: ByteArray, readLimit: Int, timeoutMs: Long): ConvertReply {
        val deadline = SystemClock.uptimeMillis() + timeoutMs
        if (!lock.tryLock(timeoutMs, TimeUnit.MILLISECONDS)) {
            return ConvertReply(ConvertReply.BUSY, null, "an earlier conversion held the converter for $timeoutMs ms")
        }
        try {
            main.removeCallbacks(idleUnbind)
            var data = input
            // HEIF/AVIF: the platform's media service decodes them; the converter fits the pixels.
            if (op == ConvertNative.IMAGE && PlatformImages.isHeifOrAvif(input)) {
                when (val d = PlatformImages.decode(input, left(deadline))) {
                    is PlatformImages.Outcome.Reply -> return d.reply
                    is PlatformImages.Outcome.Jpeg -> data = d.bytes
                }
            }
            return call(context, op, params, data, readLimit, timeoutMs, deadline)
        } finally {
            main.postDelayed(idleUnbind, IDLE_UNBIND_MS)
            lock.unlock()
        }
    }

    /** Drops the warm binding (the self-tests measure a cold bind). */
    fun unbindForTest() = lock.withLock { unbind("test") }

    private fun call(context: Context, op: Int, params: LongArray, input: ByteArray, readLimit: Int, timeoutMs: Long, deadline: Long): ConvertReply {
        val b = binding?.takeIf { !it.dead } ?: bind(context)
        val bindStart = SystemClock.uptimeMillis()
        val service = try {
            if (b.service.isDone) b.service.get() else b.service.get(left(deadline), TimeUnit.MILLISECONDS)
        } catch (e: TimeoutException) {
            unbind("bind timeout")
            return ConvertReply(ConvertReply.TIMEOUT, null, "binding took over $timeoutMs ms")
        } catch (e: ExecutionException) {
            unbind("bind failed")
            return ConvertReply(ConvertReply.CRASHED, null, "bind: ${e.cause?.message}")
        }
        lastBindMs = SystemClock.uptimeMillis() - bindStart
        val (inRead, inWrite) = ParcelFileDescriptor.createPipe()
        // Until the writer thread owns it, every way out closes the input's write end.
        var writerOwns = false
        val text = try {
            val text = try {
                inRead.use { service.convert(op, params, it, input.size, timeoutMs) }
            } catch (e: RemoteException) {
                // DeadObjectException included: the process died before or during the call.
                unbind("call failed")
                return ConvertReply(ConvertReply.CRASHED, null, "call: $e")
            }
            if (text == null) {
                unbind("no pipe")
                return ConvertReply(ConvertReply.FAILED, null, "the service returned no pipe")
            }
            try {
                // The writer ends on its own: done, or EPIPE once the service is gone.
                thread(name = "convert-write") {
                    try {
                        ParcelFileDescriptor.AutoCloseOutputStream(inWrite).use { it.write(input) }
                    } catch (e: IOException) {
                        Log.i(TAG, "input write ended early: $e")
                    }
                }
                writerOwns = true
            } catch (e: Throwable) {
                text.close()
                throw e
            }
            text
        } finally {
            if (!writerOwns) inWrite.close()
        }
        text.use {
            val bytes = read(it, readLimit, deadline)
            if (bytes == null) {
                unbind("timeout")
                return ConvertReply(ConvertReply.TIMEOUT, null, "no output within $timeoutMs ms")
            }
            try {
                it.checkError()
            } catch (e: IOException) {
                val message = e.message ?: e.toString()
                if (message.contains(ConvertService.FAILED_PREFIX)) {
                    return ConvertReply(ConvertReply.FAILED, null, message)
                }
                unbind("crashed")
                return ConvertReply(ConvertReply.CRASHED, null, message)
            }
            // checkError() can miss a death (its status read does not wait), so the wire format's
            // final status byte decides: without it the converter did not finish.
            val last = bytes.lastOrNull()
            if (last != STATUS_COMPLETE && last != STATUS_CUT) {
                unbind("incomplete")
                return ConvertReply(ConvertReply.CRASHED, null, "the output ended without its status byte (${bytes.size} bytes)")
            }
            return ConvertReply(ConvertReply.OK, bytes, null)
        }
    }

    /** The milliseconds left until [deadline], at least 0. */
    private fun left(deadline: Long) = maxOf(0L, deadline - SystemClock.uptimeMillis())

    /** Reads [pfd] to EOF (at most [limit] bytes) by [deadline]; null when the deadline passed first. */
    private fun read(pfd: ParcelFileDescriptor, limit: Int, deadline: Long): ByteArray? {
        val out = ByteArrayOutputStream()
        val buf = ByteArray(64 * 1024)
        val poll = StructPollfd().apply {
            fd = pfd.fileDescriptor
            events = OsConstants.POLLIN.toShort()
        }
        while (out.size() < limit) {
            val ms = left(deadline)
            if (ms == 0L) return null
            val ready = try {
                Os.poll(arrayOf(poll), ms.toInt())
            } catch (e: ErrnoException) {
                if (e.errno == OsConstants.EINTR) continue else throw IOException(e)
            }
            if (ready == 0) return null
            val n = try {
                Os.read(pfd.fileDescriptor, buf, 0, minOf(buf.size, limit - out.size()))
            } catch (e: ErrnoException) {
                if (e.errno == OsConstants.EINTR || e.errno == OsConstants.EAGAIN) continue else throw IOException(e)
            }
            if (n <= 0) break
            out.write(buf, 0, n)
        }
        return out.toByteArray()
    }

    private fun bind(context: Context): Binding {
        unbind("rebind")
        app = context.applicationContext
        val b = bindService("convert${instances.incrementAndGet()}", Intent(app, ConvertService::class.java), ::unbindDead)
        binding = b
        return b
    }

    private fun bindService(instance: String, intent: Intent, onDead: (Binding, String) -> Unit): Binding {
        val b = Binding(instance, onDead)
        // BIND_NOT_PERCEPTIBLE: below the app's importance, so the low-memory killer reclaims a
        // ballooning converter before the app (option a: no cap of our own).
        val flags = Context.BIND_AUTO_CREATE or Context.BIND_NOT_PERCEPTIBLE
        if (!app.bindIsolatedService(intent, flags, b.instance, callbacks, b)) {
            app.unbindService(b)
            throw IllegalStateException("bindIsolatedService(${b.instance}) refused")
        }
        return b
    }

    /** The bindings of the streamed conversions not yet closed, by handle. */
    private val streams = ConcurrentHashMap<Int, Binding>()

    /** Test evidence: opened when the process of the last closed stream has died. */
    @Volatile
    var lastStreamDeath: CountDownLatch? = null
        private set

    /**
     * Starts [op] with [params] on what [input] gives, in a service process of its own, beside
     * [convert]'s one-at-a-time calls. The caller keeps [input] and closes it. Ends with
     * [streamClose], which the caller owes for every stream returned. Blocks while the service
     * binds; throws when it cannot start.
     */
    fun stream(context: Context, op: Int, params: LongArray, input: ParcelFileDescriptor): Stream {
        app = context.applicationContext
        val handle = instances.incrementAndGet()
        val intent = Intent(app, ConvertService::class.java)
        DebugHooks.convertStreamIntent(intent)
        // A dead process is unbound at once, so the system does not restart it for nobody.
        val b = bindService("convert$handle", intent) { _, why -> Log.i(TAG, "stream $handle: $why"); streamClose(handle) }
        streams[handle] = b
        try {
            val output = b.service.get(BIND_TIMEOUT_MS, TimeUnit.MILLISECONDS).stream(op, params, input)
                ?: throw IllegalStateException("the service returned no pipe")
            return Stream(handle, output)
        } catch (e: Exception) {
            streamClose(handle)
            throw e
        }
    }

    /** Ends stream [handle] by unbinding it, which kills its process; a closed one is ignored. */
    fun streamClose(handle: Int) {
        val b = streams.remove(handle) ?: return
        val died = CountDownLatch(1)
        lastStreamDeath = died
        try {
            val service = if (b.service.isDone) b.service.get() else null
            service?.asBinder()?.linkToDeath({ died.countDown() }, 0) ?: died.countDown()
        } catch (e: Exception) {
            // Already dead.
            died.countDown()
        }
        try {
            app.unbindService(b)
        } catch (e: IllegalArgumentException) {
            // Already unbound by the system.
        }
    }

    /** Unbinds the current binding, if any; the system then kills its isolated process. */
    private fun unbind(why: String) {
        val b = binding ?: return
        binding = null
        Log.i(TAG, "unbinding ${b.instance}: $why")
        try {
            app.unbindService(b)
        } catch (e: IllegalArgumentException) {
            // Already unbound by the system.
        }
    }
}
