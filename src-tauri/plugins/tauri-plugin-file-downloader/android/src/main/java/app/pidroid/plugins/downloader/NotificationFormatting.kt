package app.pidroid.plugins.downloader

/**
 * Pure, Android-framework-free notification-content formatting.
 *
 * Deliberately has NO `Context`/`android.*` import anywhere in this file —
 * that purity is REQUIRED, not incidental: Task 4 (see
 * `docs/superpowers/plans/2026-08-08-download-notification-actions.md`)
 * unit-tests these functions with plain JUnit, no Robolectric, and that is
 * only possible as long as this file stays framework-free. If you're
 * tempted to thread a `Context` through here for some future formatting
 * need, don't — put that logic in `DownloadEngine.buildNotification`
 * instead, which already composes these with Android-side state.
 */

/**
 * 0-100 download percentage, or null if `totalBytes` isn't known yet
 * (<= 0) — matches this engine's own "0 = unknown total" convention (see
 * `DownloadEngine.emitCurrentState` / `listDownloads`).
 */
fun formatPercent(bytesDownloaded: Long, totalBytes: Long): Int? {
    if (totalBytes <= 0) return null
    val pct = (bytesDownloaded * 100 / totalBytes).toInt()
    return pct.coerceIn(0, 100)
}

/**
 * Human-readable remaining-time estimate ("less than a minute", "2
 * minutes", "1 hour 5 minutes"), à la `DownloadManager`'s own notification
 * — derived from `remainingBytes / bytesPerSecond`.
 *
 * Returns null when the estimate isn't meaningful: `bytesPerSecond <= 0`
 * (no samples yet, or a genuinely stalled transfer), `remainingBytes <= 0`
 * (nothing left, or the caller has no reliable total to derive it from —
 * pass 0 or negative in that case), matching `buildNotification`'s own
 * "unknown total -> indeterminate" convention.
 */
fun formatRemainingTime(remainingBytes: Long, bytesPerSecond: Double): String? {
    if (bytesPerSecond <= 0.0 || remainingBytes <= 0) return null
    val totalSeconds = (remainingBytes / bytesPerSecond).toLong()
    if (totalSeconds < 60) return "less than a minute"
    val totalMinutes = totalSeconds / 60
    val hours = totalMinutes / 60
    val minutes = totalMinutes % 60
    return when {
        hours <= 0 -> pluralize(minutes, "minute")
        minutes <= 0 -> pluralize(hours, "hour")
        else -> "${pluralize(hours, "hour")} ${pluralize(minutes, "minute")}"
    }
}

private fun pluralize(count: Long, unit: String): String =
    if (count == 1L) "$count $unit" else "$count ${unit}s"

/**
 * Human-readable byte count ("512 B", "12.3 MB", "1.0 GB"). No existing
 * utility for this anywhere in this Kotlin codebase (checked before
 * writing this) — small enough to keep here rather than its own file.
 * Binary (1024) units, one decimal place above the KB threshold.
 */
fun formatByteSize(bytes: Long): String {
    if (bytes < 1024) return "$bytes B"
    val units = arrayOf("KB", "MB", "GB", "TB")
    var value = bytes / 1024.0
    var unitIndex = 0
    while (value >= 1024 && unitIndex < units.size - 1) {
        value /= 1024.0
        unitIndex++
    }
    // Locale.ROOT: this is a notification content string, not user-locale
    // number formatting -- a comma-decimal locale must not turn "1.5 KB"
    // into "1,5 KB".
    return String.format(java.util.Locale.ROOT, "%.1f %s", value, units[unitIndex])
}
