package app.pidroid.debug

/**
 * Debug build only: the self-tests' way into the core (`core/pidroid-core/src/jni/debug.rs`,
 * compiled with `test-hooks`). [debugCall] takes an op and its JSON arguments and returns JSON;
 * a failure is `{"error"}`, never thrown. [startMockProvider] starts the in-app mock model server
 * ([MockProvider]). The library is loaded by `app.pidroid.core.Native`.
 */
object DebugNative {
    init {
        System.loadLibrary("pidroid_core")
    }

    @JvmStatic
    external fun debugCall(op: String, json: String): String

    /** `{"origin"}` of the running mock (started now or before), or `{"error"}`: why it did not start. */
    @JvmStatic
    external fun startMockProvider(): String
}
