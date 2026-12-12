package app.pidroid.runtime

/**
 * The JS runtime child's JNI entry (`core/runtime/src/android.rs`), in `libpidroid_runtime.so`:
 * QuickJS, the shims, the agent bundle and the child's serve loop, nothing of `pidroid-core`.
 * Only [RuntimeService], in its isolated process, loads it; the app process never does, and that
 * process never loads `libpidroid_core.so`.
 */
object RuntimeNative {
    init {
        System.loadLibrary("pidroid_runtime")
    }

    /**
     * Serves one child of [kind] (0: a sandbox job) over [inFd] (frames in) and [outFd] (frames
     * out), which it owns. Never returns: the process exits when the job ends or its input does.
     */
    @JvmStatic
    external fun serve(inFd: Int, outFd: Int, kind: Int)
}
