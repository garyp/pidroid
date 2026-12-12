package app.pidroid.device

/**
 * Rust's `pidroid:device` caps again (`core/pidroid-core/src/device.rs`), counted as Rust counts
 * them: characters are Unicode code points (Rust's `chars()`), not UTF-16 units, so everything
 * Rust accepts passes here too; a text's size is its UTF-8 bytes. Pure, so it is unit-tested.
 */
object DeviceLimits {
    const val MAX_TITLE_CHARS = 100
    const val MAX_NOTIFY_TEXT_CHARS = 1_000
    const val MAX_SHARE_TEXT_BYTES = 100 * 1024

    /** [s]'s length in code points. */
    fun chars(s: String): Int = s.codePointCount(0, s.length)

    /** A notification's or a shared text's title: at most [MAX_TITLE_CHARS] characters. */
    fun titleFits(title: String): Boolean = chars(title) <= MAX_TITLE_CHARS

    /** A notification title: not blank, fits, and not posing as PiDroid's own (F10). */
    fun notifyTitleOk(title: String): Boolean =
        title.isNotBlank() && titleFits(title) && !title.trimStart().startsWith("PiDroid", ignoreCase = true)

    fun notifyTextFits(text: String): Boolean = chars(text) <= MAX_NOTIFY_TEXT_CHARS

    fun shareTextFits(text: String): Boolean = text.toByteArray(Charsets.UTF_8).size <= MAX_SHARE_TEXT_BYTES
}
