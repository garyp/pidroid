package app.pidroid

import android.app.Activity
import android.app.Application
import android.content.Context
import android.content.Intent
import app.pidroid.runtime.IRuntime
import io.flutter.plugin.common.BinaryMessenger

/** The device build has no test hooks. */
object DebugHooks {
    /** Sign-in pages are `https://` only (W9; SignInUrlTest reads this literal). */
    const val signInTestHosts: Boolean = false

    /** No mock: the agent talks to the real provider. */
    fun beforeInit(app: Application): String? = null

    /** The device build always talks to the real GitHub. */
    fun githubMockOrigin(context: Context): String? = null

    /** No self-tests. */
    fun afterInit(app: Application) {}

    /** No debug links. */
    fun isRecreateLink(intent: Intent): Boolean = false

    /** No self-test passphrase: the user types it and confirms. */
    fun restorePassphrase(intent: Intent): String? = null

    /** Nothing to report. */
    fun restoreFinished(result: String) {}

    /** No test channel. */
    fun configureEngine(activity: Activity, messenger: BinaryMessenger) {}

    /** A codemode child only ever serves scripts. */
    fun codemodeIsolationReport(intent: Intent): String? = null

    /** A runtime child only ever serves the runtime. */
    fun runtimeIsolationReport(intent: Intent): String? = null

    /** The isolated converter never fails on purpose. */
    fun convertCrashMidCall(input: ByteArray): Boolean = false

    /** A streamed conversion's bind carries nothing extra. */
    fun convertStreamIntent(intent: Intent) {}

    /** The converter's process has no test limits. */
    fun convertServiceBound(intent: Intent) {}

    /** No kill evidence: nothing keeps a spawned runtime child. */
    fun runtimeSpawned(handle: Int, kind: Int, pid: Int, service: IRuntime) {}

    /** No kill evidence: nothing keeps a killed child's binder. */
    fun runtimeKilled(handle: Int) {}

    /** No perf record. */
    fun runtimeMemory(): LongArray? = null

    /** No test pin: the device build trusts only Rust's built-in Anytype certificate. */
    fun anytypeTestPin(context: Context): String? = null
}
