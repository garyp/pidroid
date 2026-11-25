package app.pidroid.spike

/** JNI bindings into `pidroid-core` (`core/pidroid-core/src/jni.rs`). Every call blocks. */
object Native {
    init {
        System.loadLibrary("pidroid_core")
    }

    /**
     * Five cold boots, then turns in one conversation, then (mock only) a turn whose runtime is
     * poisoned mid-stream and resumed. With [mockOrigin] `null` the agent calls the real
     * Anthropic API with [apiKey] (one turn; kill/resume skipped).
     *
     * Returns JSON `{mode, bootMs: number[], turnOverheadMs: number[], turnOk, killResumeOk, errors}`.
     */
    @JvmStatic
    external fun runSpike(dataDir: String, mockOrigin: String?, apiKey: String): String

    /** Pi Durable's storage conformance suite; [conformanceSource] is `assets/conformance.mjs`. */
    @JvmStatic
    external fun runStorageConformance(dataDir: String, conformanceSource: String): String
}
