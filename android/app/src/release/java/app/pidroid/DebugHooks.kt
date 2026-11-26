package app.pidroid

import android.app.Application

/** The device build has no test hooks. */
object DebugHooks {
    /** No mock: the agent talks to the real provider. */
    fun beforeInit(app: Application): String? = null

    /** No self-tests. */
    fun afterInit(app: Application) {}
}
