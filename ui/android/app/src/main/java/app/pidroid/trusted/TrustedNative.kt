package app.pidroid.trusted

/**
 * The trusted process's JNI entry (`core/runtime/src/android.rs`), in `libpidroid_runtime.so`:
 * the engine and the trusted bundle embedded in the library. Only [TrustedService], in its
 * isolated process, loads it through this object.
 */
object TrustedNative {
    init {
        System.loadLibrary("pidroid_runtime")
    }

    /** Serves the trusted bundle over [inFd] and [outFd], which it owns. Never returns. */
    @JvmStatic
    external fun serve(inFd: Int, outFd: Int)
}
