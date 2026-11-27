package app.pidroid.html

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
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock
import kotlin.concurrent.thread

/**
 * A [HtmlTextClient.convert] result, read by Rust (`jni/bridge.rs`): [status] [OK] with [bytes]
 * (the converter's wire format), or [TIMEOUT], [CRASHED] or [FAILED] with [message].
 */
class HtmlTextReply(@JvmField val status: Int, @JvmField val bytes: ByteArray?, @JvmField val message: String?) {
    companion object {
        const val OK = 0
        const val TIMEOUT = 1
        const val CRASHED = 2
        const val FAILED = 3
    }
}

/**
 * The app side of the isolated HTML converter (plan 1d Task 8b): binds [HtmlTextService] with
 * `Context.bindIsolatedService` (API 29; each binding gets a new instance name, so a rebind never
 * reaches a process that is still being torn down), keeps that binding warm between calls and
 * drops it after [IDLE_UNBIND_MS] without one. HTML goes to the service through a pipe
 * (`ParcelFileDescriptor.createPipe`), and text comes back through the reliable pipe the service
 * returns (`createReliablePipe`: `checkError()` tells a clean end from a remote error or crash);
 * no page bytes travel in a Parcel.
 *
 * At the deadline the client stops reading and unbinds: an isolated process with no service
 * left is killed by the system (AOSP `OomAdjuster`: "isolated not needed"), and the service's
 * own watchdog kills it a second later in any case. The next call binds a fresh instance. A
 * crash (the converter running out of memory included) is a dead remote: `onServiceDisconnected`,
 * a `DeadObjectException`, or `checkError()` reporting "Remote side is dead".
 *
 * Calls run one at a time; each blocks its caller (Rust calls from a blocking thread).
 */
object HtmlTextClient {
    private const val TAG = "PidroidHtml"

    /** The wire format's status bytes (`pidroid-html-wire`): complete, cut. */
    private const val STATUS_COMPLETE: Byte = 0xFE.toByte()
    private const val STATUS_CUT: Byte = 0xFF.toByte()

    /** How long a warm binding is kept without a call. */
    const val IDLE_UNBIND_MS = 60_000L

    /** One binding to one service instance. */
    private class Binding(val instance: String) : ServiceConnection {
        val service = CompletableFuture<IHtmlText>()

        @Volatile
        var dead = false

        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            service.complete(IHtmlText.Stub.asInterface(binder))
        }

        override fun onServiceDisconnected(name: ComponentName) = died("disconnected")

        override fun onBindingDied(name: ComponentName) = died("binding died")

        override fun onNullBinding(name: ComponentName) = died("null binding")

        private fun died(why: String) {
            dead = true
            service.completeExceptionally(RemoteException("$instance: $why"))
            unbindDead(this, why)
        }
    }

    private val lock = ReentrantLock()
    private val callbacks = Executors.newSingleThreadExecutor { Thread(it, "html-binding") }
    private val main = Handler(Looper.getMainLooper())
    private var binding: Binding? = null
    private var instances = 0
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
     * Converts [html] in the isolated service: at most [maxOut] bytes of text (wire format), within
     * [timeoutMs] from this call's start, waiting for an earlier call and binding included.
     */
    fun convert(context: Context, html: ByteArray, maxOut: Int, timeoutMs: Long): HtmlTextReply {
        val deadline = SystemClock.uptimeMillis() + timeoutMs
        if (!lock.tryLock(timeoutMs, TimeUnit.MILLISECONDS)) {
            return HtmlTextReply(HtmlTextReply.TIMEOUT, null, "an earlier conversion held the converter for $timeoutMs ms")
        }
        try {
            main.removeCallbacks(idleUnbind)
            return call(context, html, maxOut, timeoutMs, deadline)
        } finally {
            main.postDelayed(idleUnbind, IDLE_UNBIND_MS)
            lock.unlock()
        }
    }

    /** Drops the warm binding (the self-tests measure a cold bind). */
    fun unbindForTest() = lock.withLock { unbind("test") }

    private fun call(context: Context, html: ByteArray, maxOut: Int, timeoutMs: Long, deadline: Long): HtmlTextReply {
        val b = binding?.takeIf { !it.dead } ?: bind(context)
        val bindStart = SystemClock.uptimeMillis()
        val service = try {
            if (b.service.isDone) b.service.get() else b.service.get(left(deadline), TimeUnit.MILLISECONDS)
        } catch (e: TimeoutException) {
            unbind("bind timeout")
            return HtmlTextReply(HtmlTextReply.TIMEOUT, null, "binding took over $timeoutMs ms")
        } catch (e: ExecutionException) {
            unbind("bind failed")
            return HtmlTextReply(HtmlTextReply.CRASHED, null, "bind: ${e.cause?.message}")
        }
        lastBindMs = SystemClock.uptimeMillis() - bindStart
        val (htmlRead, htmlWrite) = ParcelFileDescriptor.createPipe()
        // Until the writer thread owns it, every way out closes the HTML write end.
        var writerOwns = false
        val text = try {
            val text = try {
                htmlRead.use { service.convert(it, maxOut, timeoutMs) }
            } catch (e: RemoteException) {
                // DeadObjectException included: the process died before or during the call.
                unbind("call failed")
                return HtmlTextReply(HtmlTextReply.CRASHED, null, "call: $e")
            }
            if (text == null) {
                unbind("no pipe")
                return HtmlTextReply(HtmlTextReply.FAILED, null, "the service returned no pipe")
            }
            try {
                // The writer ends on its own: done, or EPIPE once the service is gone.
                thread(name = "html-write") {
                    try {
                        ParcelFileDescriptor.AutoCloseOutputStream(htmlWrite).use { it.write(html) }
                    } catch (e: IOException) {
                        Log.i(TAG, "HTML write ended early: $e")
                    }
                }
                writerOwns = true
            } catch (e: Throwable) {
                text.close()
                throw e
            }
            text
        } finally {
            if (!writerOwns) htmlWrite.close()
        }
        text.use {
            val bytes = read(it, maxOut + 1, deadline)
            if (bytes == null) {
                unbind("timeout")
                return HtmlTextReply(HtmlTextReply.TIMEOUT, null, "no text within $timeoutMs ms")
            }
            try {
                it.checkError()
            } catch (e: IOException) {
                val message = e.message ?: e.toString()
                if (message.contains(HtmlTextService.FAILED_PREFIX)) {
                    return HtmlTextReply(HtmlTextReply.FAILED, null, message)
                }
                unbind("crashed")
                return HtmlTextReply(HtmlTextReply.CRASHED, null, message)
            }
            // checkError() can miss a death (its status read does not wait), so the wire format's
            // final status byte decides: without it the converter did not finish.
            val last = bytes.lastOrNull()
            if (last != STATUS_COMPLETE && last != STATUS_CUT) {
                unbind("incomplete")
                return HtmlTextReply(HtmlTextReply.CRASHED, null, "the text ended without its status byte (${bytes.size} bytes)")
            }
            return HtmlTextReply(HtmlTextReply.OK, bytes, null)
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
        val b = Binding("html${++instances}")
        val intent = Intent(app, HtmlTextService::class.java)
        // BIND_NOT_PERCEPTIBLE: below the app's importance, so the low-memory killer reclaims a
        // ballooning converter before the app (option a: no cap of our own).
        val flags = Context.BIND_AUTO_CREATE or Context.BIND_NOT_PERCEPTIBLE
        if (!app.bindIsolatedService(intent, flags, b.instance, callbacks, b)) {
            app.unbindService(b)
            throw IllegalStateException("bindIsolatedService(${b.instance}) refused")
        }
        binding = b
        return b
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
