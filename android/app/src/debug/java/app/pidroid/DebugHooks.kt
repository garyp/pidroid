package app.pidroid

import android.app.Application
import android.util.Log
import app.pidroid.debug.MockServer

/** Debug-build hooks around the core's init. */
object DebugHooks {
    private var mock: MockServer? = null

    /**
     * Starts the in-app mock provider and returns its origin, so the debug build never talks to
     * the real API: its turns are answered with the `anthropic_hello.sse` fixture.
     */
    fun beforeInit(app: Application): String? {
        val server = mock ?: run {
            val sse = app.assets.open("anthropic_hello.sse").use { it.readBytes().decodeToString() }
            MockServer(sse).start().also { mock = it }
        }
        Log.i("Pidroid", "debug: mock provider at ${server.origin}")
        return server.origin
    }
}
