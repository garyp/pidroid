package app.pidroid.html

/**
 * The HTML converter's JNI entry (`core/html-text/src/android.rs`), in `libpidroid_html_text.so`:
 * html2text and nothing else. Only [HtmlTextService], in its isolated process, loads it; the app
 * process never does, and that process never loads `libpidroid_core.so`.
 */
object HtmlTextNative {
    init {
        System.loadLibrary("pidroid_html_text")
    }

    /**
     * [html] (UTF-8) as text in the converter's wire format: at most [maxOut] bytes of UTF-8, then
     * the byte 0xFF if the text was cut. Throws a `RuntimeException` if html2text fails. Unbounded
     * in time and memory on hostile pages: the caller's process is the bound.
     */
    @JvmStatic
    external fun convert(html: ByteArray, maxOut: Int): ByteArray
}
