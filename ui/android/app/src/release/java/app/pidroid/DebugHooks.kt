package app.pidroid

import android.app.Application
import android.content.Intent

/** The device build has no test hooks. */
object DebugHooks {
    /** No mock: the agent talks to the real provider. */
    fun beforeInit(app: Application): String? = null

    /** No self-tests. */
    fun afterInit(app: Application) {}

    /** No debug links. */
    fun isRecreateLink(intent: Intent): Boolean = false

    /** No self-test passphrase: the user types it and confirms. */
    fun restorePassphrase(intent: Intent): String? = null

    /** Nothing to report. */
    fun restoreFinished(result: String) {}

    /** The isolated converter never fails on purpose. */
    fun convertCrashMidCall(input: ByteArray): Boolean = false
}
