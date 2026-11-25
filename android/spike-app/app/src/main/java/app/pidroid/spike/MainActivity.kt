package app.pidroid.spike

import android.app.Activity
import android.os.Bundle
import android.util.Log
import android.widget.TextView
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

object Spike {
    const val TAG = "PidroidSpike"

    /** Logs [msg] under [TAG], split into pieces logcat does not truncate. */
    fun log(msg: String) {
        msg.chunked(3000).forEach { Log.i(TAG, it) }
    }

    fun median(xs: List<Double>): Double {
        if (xs.isEmpty()) return Double.NaN
        val s = xs.sorted()
        return if (s.size % 2 == 1) s[s.size / 2] else (s[s.size / 2 - 1] + s[s.size / 2]) / 2
    }
}

/**
 * Runs the spike on a background thread and logs each result to logcat (tag `PidroidSpike`).
 *
 * Mock mode (default): an in-app [MockServer] serves `assets/anthropic_hello.sse`; key `test-key`.
 *
 * Real mode (`--es mode real --es apiKey <key>`): `runSpike` gets `mockOrigin = null` and the
 * key from the launch intent, so one turn goes to the real Anthropic API. The key is never
 * logged or stored.
 *
 * `--ez skipConformance true` skips the storage conformance run.
 */
class MainActivity : Activity() {
    companion object {
        private val started = AtomicBoolean(false)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val status = TextView(this).apply { text = "PiDroid spike running; see logcat -s ${Spike.TAG}" }
        setContentView(status)
        if (!started.compareAndSet(false, true)) return

        val real = intent.getStringExtra("mode") == "real"
        val realKey = intent.getStringExtra("apiKey")
        val skipConformance = intent.getBooleanExtra("skipConformance", false)
        val dataDir = File(filesDir, "spike").apply { mkdirs() }.absolutePath

        thread(name = "pidroid-spike") {
            try {
                Spike.log("start: mode=${if (real) "real" else "mock"} abi=${android.os.Build.SUPPORTED_ABIS.joinToString()} sdk=${android.os.Build.VERSION.SDK_INT} device=${android.os.Build.MODEL}")
                if (real) {
                    if (realKey.isNullOrBlank()) {
                        Spike.log("runSpike: not run: real mode needs --es apiKey <key>")
                    } else {
                        Spike.log("runSpike: " + Native.runSpike(dataDir, null, realKey))
                    }
                } else {
                    runMock(dataDir)
                }
                if (!skipConformance) {
                    val source = assets.open("conformance.mjs").use { it.readBytes().toString(Charsets.UTF_8) }
                    Spike.log("conformance: " + Native.runStorageConformance(dataDir, source))
                }
                Spike.log("done")
                runOnUiThread { status.text = "PiDroid spike done; see logcat -s ${Spike.TAG}" }
            } catch (t: Throwable) {
                Log.e(Spike.TAG, "spike failed", t)
            }
        }
    }

    private fun runMock(dataDir: String) {
        val sse = assets.open("anthropic_hello.sse").use { it.readBytes().toString(Charsets.UTF_8) }
        MockServer(sse).start().use { mock ->
            mock.stallArmed.set(true)
            Spike.log("mock: serving on ${mock.origin}")
            Spike.log("runSpike: " + Native.runSpike(dataDir, mock.origin, "test-key"))
            val all = synchronized(mock.serveMs) { mock.serveMs.toList() }
            // The first ten non-stalled requests are the ten turns; any later one is the resume.
            val turns = all.take(10)
            Spike.log("mockMs: turns=${turns.map { "%.3f".format(it) }} median=${"%.3f".format(Spike.median(turns))} other=${all.drop(10).map { "%.3f".format(it) }}")
        }
    }
}
