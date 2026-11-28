package app.pidroid

import android.app.Application
import android.content.Intent
import android.util.Log
import app.pidroid.debug.MockServer
import app.pidroid.debug.SelfTest
import app.pidroid.restore.Restore
import java.io.IOException

/** Debug-build hooks around the core's init. */
object DebugHooks {
    /** The in-app mock provider, once [beforeInit] started it. */
    @Volatile
    var mock: MockServer? = null
        private set

    /** Why the in-app mock is not running, or null when it is. */
    @Volatile
    var mockError: String? = null
        private set

    /**
     * Starts the in-app mock provider and returns its origin, so the debug build never talks to
     * the real API: its turns are answered with the `anthropic_hello.sse` fixture (and the
     * scripted turns of [MockServer]'s markers). If the mock
     * cannot start (its port is taken), the origin is returned anyway, so the core still never
     * reaches the real API; turns then fail, and [mockError] says why.
     */
    fun beforeInit(app: Application): String? {
        mock?.let { return it.origin }
        return try {
            fun asset(name: String) = app.assets.open(name).use { it.readBytes().decodeToString() }
            val scripts = mapOf(
                MockServer.TOOL_WRITE_MARKER to asset("anthropic_tool_write.sse"),
                MockServer.RENDER_UI_MARKER to asset("anthropic_render_ui.sse"),
                MockServer.GREP_MARKER to asset("anthropic_tool_grep.sse"),
            )
            val server = MockServer(asset("anthropic_hello.sse"), scripts).start().also { mock = it }
            Log.i("Pidroid", "debug: mock provider at ${server.origin}")
            if (SelfTest.stallOnResume(app)) server.stallArmed.set(true)
            server.origin
        } catch (e: IOException) {
            mockError = "mock provider did not start on 127.0.0.1:${MockServer.PORT}: $e"
            Log.e("Pidroid", "debug: $mockError")
            "http://127.0.0.1:${MockServer.PORT}"
        }
    }

    /** After init: resumes a self-test that ended its process (`filesDir/selftest/pending.json`). */
    fun afterInit(app: Application) {
        SelfTest.resumePending(app)
    }

    /** `MainActivity`: `pidroid-debug://recreate` recreates the activity (a new Flutter engine). */
    fun isRecreateLink(intent: Intent): Boolean =
        intent.action == Intent.ACTION_VIEW && intent.data?.scheme == "pidroid-debug" && intent.data?.host == "recreate"

    /** `RestoreActivity`: the self-test's passphrase (extra `debugPassphrase`), confirmed at once. */
    fun restorePassphrase(intent: Intent): String? = intent.getStringExtra(Restore.EXTRA_DEBUG_PASSPHRASE)

    /** `RestoreActivity` (the `:restore` process): the self-test log gets the result. */
    fun restoreFinished(result: String) {
        Log.i("PidroidTest", "INFO restore: $result")
    }

    /** The start of an input that makes the isolated converter die part way (suite `html`). */
    const val HTML_CRASH_MARKER = "<!--pidroid-selftest-crash-mid-call-->"

    /**
     * ConvertService: whether [input] asks it to die part way through its output (it writes a few
     * bytes, then kills its process), so a self-test can check the client reports a crash.
     */
    fun convertCrashMidCall(input: ByteArray): Boolean =
        input.size >= HTML_CRASH_MARKER.length &&
            String(input, 0, HTML_CRASH_MARKER.length, Charsets.ISO_8859_1) == HTML_CRASH_MARKER
}
