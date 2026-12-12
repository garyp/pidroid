package app.pidroid.codemode

/**
 * The codemode child's JNI entry (`core/codemode/src/android.rs`), in `libpidroid_codemode.so`:
 * the VM (QuickJS with upstream pi-codemode's prelude) and its serve loop, nothing else. Only
 * [CodemodeService], in its isolated process, loads it; the app process never does, and that
 * process never loads `libpidroid_core.so`.
 */
object CodemodeNative {
    init {
        System.loadLibrary("pidroid_codemode")
    }

    /**
     * Serves one script over [inFd] (frames in) and [outFd] (frames out), which it owns. Never
     * returns: the process exits when the run ends or is stopped.
     */
    @JvmStatic
    external fun serve(inFd: Int, outFd: Int)
}
