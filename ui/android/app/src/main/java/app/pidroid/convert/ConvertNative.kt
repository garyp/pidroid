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

    /** Ops (pidroid-convert-wire `Op`). */
    const val HTML = 1
    const val IMAGE = 2
    const val TRANSPILE = 3
    const val BUNDLE = 4
}
