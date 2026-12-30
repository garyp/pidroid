package app.pidroid.convert

import android.app.Service
import android.content.Intent
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.util.Log
import app.pidroid.DebugHooks
import java.io.DataInputStream
import java.io.File
import kotlin.concurrent.thread

/**
 * The converter's process (plan 1d Tasks 8b and 11b): `android:isolatedProcess="true"` in its
 * own `:convert` process, not exported. An isolated process "has no permissions of its own. The
 * only communication with it is through the Service API" (the `<service>` element's
 * `android:isolatedProcess`); it runs under a fresh isolated UID with no access to the app's
 * data, network or other components. It loads only `libpidroid_convert.so` ([ConvertNative]):
 * HTML to text for `web_fetch` and image prepare for the model, every untrusted decode the app
 * makes (owner decision 2026-11-28, option A).
 *
 * HEIF (HEIC) and AVIF, which the `image` crate cannot read, never reach this process as files:
 * the platform decodes them through the media codec services, which the isolated sandbox cannot
 * reach (measured on the API 36 emulator, task-11b-report.md: SELinux denies `isolated_app` the
 * `media.resource_manager` service, `codec2_config_prop` and `/dev/hwbinder`, and `ImageDecoder`
 * crashed this process after about 5 s, for a HEIC and an AVIF still). So the client first has
 * the platform's media service decode them ([PlatformImages], `MediaMetadataRetriever`: the
 * parse and decode run in the media server and codec processes, never in the app's code; owner
 * decision 2026-11-28, option 1), and this process gets those pixels as a JPEG to fit and
 * re-encode like any other.
 *
 * The converters have no limits of their own, so the process itself is the bound: the client
 * unbinds at its deadline (the system then kills an isolated process with no services left,
 * AOSP `OomAdjuster` "isolated not needed"), and as a second line each call starts a watchdog
 * that kills this process [WATCHDOG_MARGIN_MS] after the call's deadline. Memory has no cap of
 * its own (owner decision 2026-11-27, option a): an allocation that fails kills this process,
 * and the low-memory killer reclaims it before the app (the client binds it
 * `BIND_NOT_PERCEPTIBLE`). The exceptions run streamed, in a process of their own, which limits
 * its memory ([ConvertNative.stream]): a bundle of a set of packages to what the phone has free,
 * so that a set too large fails there and takes nothing else with it, and a package's unpacking
 * to a fixed amount.
 */
class ConvertService : Service() {
    private val binder = object : IConvert.Stub() {
        override fun convert(op: Int, params: LongArray, input: ParcelFileDescriptor, size: Int, timeoutMs: Long): ParcelFileDescriptor {
            val (read, write) = ParcelFileDescriptor.createReliablePipe()
            // The binder thread returns the read end at once (closing this process's copy, as a
            // return value); the conversion runs on its own thread.
            // An 8 MB stack: html5ever and html2text recurse on deep markup, and a thread's
            // default stack on Android is about 1 MB.
            Thread(null, { run(op, params, input, size, write, timeoutMs) }, "convert", CONVERT_STACK_BYTES).start()
            return read
        }

        override fun stream(op: Int, params: LongArray, input: ParcelFileDescriptor): ParcelFileDescriptor {
            val (read, write) = ParcelFileDescriptor.createPipe()
            // Rust owns both from here.
            val inFd = input.detachFd()
            val outFd = write.detachFd()
            Thread(null, { runStream(op, params, inFd, outFd) }, "convert-stream", CONVERT_STACK_BYTES).start()
            return read
        }
    }

    /** Runs [op] from [inFd] to [outFd] ([IConvert.stream]); both are closed by the converter. */
    private fun runStream(op: Int, params: LongArray, inFd: Int, outFd: Int) {
        val started = SystemClock.uptimeMillis()
        try {
            ConvertNative.stream(op, params, inFd, outFd)
            Log.i(TAG, "op $op streamed in ${SystemClock.uptimeMillis() - started} ms; ${peakRss()}")
        } catch (e: RuntimeException) {
            // The output ends without its status byte, which the reader takes as a failure.
            Log.w(TAG, "streamed op $op failed: ${e.message}")
        }
    }

    /** Runs [op] on [size] bytes of [input] into [out] ([IConvert.convert]), under a watchdog. */
    private fun run(op: Int, params: LongArray, input: ParcelFileDescriptor, size: Int, out: ParcelFileDescriptor, timeoutMs: Long) {
        val watchdog = thread(name = "convert-watchdog", isDaemon = true) {
            try {
                Thread.sleep(timeoutMs + WATCHDOG_MARGIN_MS)
                Log.w(TAG, "conversion still running ${timeoutMs + WATCHDOG_MARGIN_MS} ms after it started; exiting")
                Process.killProcess(Process.myPid())
            } catch (_: InterruptedException) {
            }
        }
        try {
            if (size < 0 || size > MAX_INPUT_BYTES) {
                out.closeWithError("${FAILED_PREFIX}input of $size bytes")
                return
            }
            // Read into an array of exactly its size: the input is held once (Rust borrows it).
            val bytes = ByteArray(size)
            ParcelFileDescriptor.AutoCloseInputStream(input).use { DataInputStream(it).readFully(bytes) }
            if (DebugHooks.convertCrashMidCall(bytes)) {
                // Debug builds only: part of the output, then the process dies.
                ParcelFileDescriptor.AutoCloseOutputStream(out).write("partial".toByteArray())
                Process.killProcess(Process.myPid())
            }
            val started = SystemClock.uptimeMillis()
            val result = try {
                ConvertNative.run(op, params, bytes)
            } catch (e: RuntimeException) {
                out.closeWithError("$FAILED_PREFIX${e.message}")
                return
            }
            ParcelFileDescriptor.AutoCloseOutputStream(out).use { it.write(result) }
            // Sizes and times only, never content.
            Log.i(TAG, "op $op: ${bytes.size} bytes to ${result.size} in ${SystemClock.uptimeMillis() - started} ms; ${peakRss()}")
        } catch (e: Exception) {
            // The client went away (EPIPE) or a pipe broke: report it if anyone still listens.
            Log.w(TAG, "conversion abandoned: $e")
            try {
                out.closeWithError("$FAILED_PREFIX$e")
            } catch (_: Exception) {
            }
        } finally {
            watchdog.interrupt()
        }
    }

    override fun onBind(intent: Intent): IBinder {
        DebugHooks.convertServiceBound(intent)
        return binder
    }

    /** This process's peak resident set (`VmHWM` in /proc/self/status). */
    private fun peakRss(): String = try {
        File("/proc/self/status").readLines().firstOrNull { it.startsWith("VmHWM") }?.replace(Regex("\\s+"), " ") ?: "VmHWM ?"
    } catch (e: Exception) {
        "VmHWM ? ($e)"
    }

    companion object {
        private const val TAG = "PidroidConvert"

        /** After the call's deadline, how long the watchdog waits before it kills the process. */
        const val WATCHDOG_MARGIN_MS = 1_000L

        /** The conversion thread's stack size. */
        const val CONVERT_STACK_BYTES = 8L * 1024 * 1024

        /** Starts the message of a conversion that failed (not a crash) on the output pipe. */
        const val FAILED_PREFIX = "convert failed: "

        /** The most input read (the converter's image `MAX_INPUT_BYTES`). */
        const val MAX_INPUT_BYTES = 64 shl 20
    }
}
