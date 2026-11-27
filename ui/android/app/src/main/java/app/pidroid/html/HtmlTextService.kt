package app.pidroid.html

import android.app.Service
import android.content.Intent
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.util.Log
import app.pidroid.DebugHooks
import java.io.File
import kotlin.concurrent.thread

/**
 * The HTML converter's process (plan 1d Task 8b): `android:isolatedProcess="true"` in its own
 * `:html` process, not exported. An isolated process "has no permissions of its own. The only
 * communication with it is through the Service API" (the `<service>` element's
 * `android:isolatedProcess`); it runs under a fresh isolated UID with no access to the app's
 * data, network or other components. It loads only `libpidroid_html_text.so` ([HtmlTextNative]).
 *
 * html5ever and html2text have no limits, so the process itself is the bound: the client unbinds
 * at its deadline (the system then kills an isolated process with no services left, AOSP
 * `OomAdjuster` "isolated not needed"), and as a second line each call starts a watchdog that
 * kills this process [WATCHDOG_MARGIN_MS] after the call's deadline. Memory has no cap of its own
 * (owner decision 2026-11-27, option a): an allocation that fails kills this process, and the
 * low-memory killer reclaims it before the app (the client binds it `BIND_NOT_PERCEPTIBLE`).
 */
class HtmlTextService : Service() {
    private val binder = object : IHtmlText.Stub() {
        override fun convert(html: ParcelFileDescriptor, maxOut: Int, timeoutMs: Long): ParcelFileDescriptor {
            val (read, write) = ParcelFileDescriptor.createReliablePipe()
            // The binder thread returns the read end at once (closing this process's copy, as a
            // return value); the conversion runs on its own thread.
            // An 8 MB stack: html5ever and html2text recurse on deep markup, and a thread's
            // default stack on Android is about 1 MB.
            Thread(null, { run(html, write, maxOut, timeoutMs) }, "html-convert", CONVERT_STACK_BYTES).start()
            return read
        }
    }

    /** Converts [html] into [text] ([IHtmlText.convert]), under a watchdog. */
    private fun run(html: ParcelFileDescriptor, text: ParcelFileDescriptor, maxOut: Int, timeoutMs: Long) {
        val watchdog = thread(name = "html-watchdog", isDaemon = true) {
            try {
                Thread.sleep(timeoutMs + WATCHDOG_MARGIN_MS)
                Log.w(TAG, "conversion still running ${timeoutMs + WATCHDOG_MARGIN_MS} ms after it started; exiting")
                Process.killProcess(Process.myPid())
            } catch (_: InterruptedException) {
            }
        }
        try {
            val input = ParcelFileDescriptor.AutoCloseInputStream(html).use { it.readBytes() }
            if (DebugHooks.htmlCrashMidCall(input)) {
                // Debug builds only: part of the text, then the process dies.
                ParcelFileDescriptor.AutoCloseOutputStream(text).write("partial".toByteArray())
                Process.killProcess(Process.myPid())
            }
            val started = SystemClock.uptimeMillis()
            val out = try {
                HtmlTextNative.convert(input, maxOut)
            } catch (e: RuntimeException) {
                text.closeWithError("$FAILED_PREFIX${e.message}")
                return
            }
            ParcelFileDescriptor.AutoCloseOutputStream(text).use { it.write(out) }
            // Sizes and times only, never content.
            Log.i(TAG, "converted ${input.size} bytes to ${out.size} in ${SystemClock.uptimeMillis() - started} ms; ${peakRss()}")
        } catch (e: Exception) {
            // The client went away (EPIPE) or a pipe broke: report it if anyone still listens.
            Log.w(TAG, "conversion abandoned: $e")
            try {
                text.closeWithError("$FAILED_PREFIX$e")
            } catch (_: Exception) {
            }
        } finally {
            watchdog.interrupt()
        }
    }

    override fun onBind(intent: Intent): IBinder = binder

    /** This process's peak resident set (`VmHWM` in /proc/self/status). */
    private fun peakRss(): String = try {
        File("/proc/self/status").readLines().firstOrNull { it.startsWith("VmHWM") }?.replace(Regex("\\s+"), " ") ?: "VmHWM ?"
    } catch (e: Exception) {
        "VmHWM ? ($e)"
    }

    companion object {
        private const val TAG = "PidroidHtml"

        /** After the call's deadline, how long the watchdog waits before it kills the process. */
        const val WATCHDOG_MARGIN_MS = 1_000L

        /** The conversion thread's stack size. */
        const val CONVERT_STACK_BYTES = 8L * 1024 * 1024

        /** Starts the message of a conversion that failed (not a crash) on the text pipe. */
        const val FAILED_PREFIX = "convert failed: "
    }
}
