package app.pidroid.convert

/**
 * The converter's JNI entries (`core/convert/src/android.rs`), in `libpidroid_convert.so`:
 * html2text, the `image` crate, oxc (extensions' TypeScript) and Rolldown (PiDroid's JS build), nothing else. Only [ConvertService], in its isolated process,
 * loads it; the app process never does, and that process never loads `libpidroid_core.so`.
 */
object ConvertNative {
    init {
        System.loadLibrary("pidroid_convert")
    }

    /**
     * Op [op] with [params] on [input]: the converter's wire format (it ends in a status byte).
     * Throws a `RuntimeException` on bad arguments or when html2text fails. Unbounded in time
     * and memory on hostile input: the caller's process is the bound.
     */
    @JvmStatic
    external fun run(op: Int, params: LongArray, input: ByteArray): ByteArray

    /**
     * Op [op] with [params] from the descriptor [inFd] to the descriptor [outFd], both of which
     * it takes and closes. The input is read to its end; the wire format is written when the
     * op has made it. Throws a `RuntimeException` on bad arguments or a failed conversion; a
     * bundle that fails also says why in its output. An unpack, and a bundle whose `params` state
     * its memory, first limit this process, so either is the last call this process makes. One
     * that cannot be limited does not run, and its output says why.
     */
    @JvmStatic
    external fun stream(op: Int, params: LongArray, inFd: Int, outFd: Int)

    /**
     * Debug measurements: caps this process's memory at what it has now plus [headroomBytes],
     * with `RLIMIT_AS` ([kind] 0, address space) or `RLIMIT_DATA` ([kind] 1, private writable
     * memory). Returns what was set, or why it was not.
     */
    @JvmStatic
    external fun limitMemory(kind: Int, headroomBytes: Long): String

    /** Ops (pidroid-convert-wire `Op`). */
    const val HTML = 1
    const val IMAGE = 2
    const val TRANSPILE = 3
    const val BUNDLE = 4
    const val UNPACK = 5
}
