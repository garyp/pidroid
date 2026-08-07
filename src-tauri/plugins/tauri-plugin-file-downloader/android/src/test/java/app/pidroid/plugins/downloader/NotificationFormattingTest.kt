package app.pidroid.plugins.downloader

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * Sanity coverage for the pure, plain-JUnit-testable formatting functions
 * `buildNotification` composes. Task 4 (see
 * `docs/superpowers/plans/2026-08-08-download-notification-actions.md`)
 * owns the fuller Robolectric-backed notification-content suite; these are
 * just enough to pin down the obvious edge cases (unknown total, no speed
 * sample yet, zero/negative inputs) while this task lands.
 */
class NotificationFormattingTest {

    @Test
    fun `formatPercent is null for an unknown total`() {
        assertNull(formatPercent(bytesDownloaded = 0, totalBytes = 0))
        assertNull(formatPercent(bytesDownloaded = 100, totalBytes = -1))
    }

    @Test
    fun `formatPercent computes and clamps`() {
        assertEquals(0, formatPercent(bytesDownloaded = 0, totalBytes = 100))
        assertEquals(50, formatPercent(bytesDownloaded = 50, totalBytes = 100))
        assertEquals(100, formatPercent(bytesDownloaded = 100, totalBytes = 100))
        // A late byte-count overshoot (e.g. an override racing a total
        // update) must not report over 100%.
        assertEquals(100, formatPercent(bytesDownloaded = 150, totalBytes = 100))
    }

    @Test
    fun `formatRemainingTime is null when the estimate is not meaningful`() {
        assertNull("no speed sample yet", formatRemainingTime(remainingBytes = 1_000_000, bytesPerSecond = 0.0))
        assertNull("negative speed", formatRemainingTime(remainingBytes = 1_000_000, bytesPerSecond = -5.0))
        assertNull("nothing left", formatRemainingTime(remainingBytes = 0, bytesPerSecond = 1_000.0))
        assertNull("unknown total signalled as <= 0 remaining", formatRemainingTime(remainingBytes = -1, bytesPerSecond = 1_000.0))
    }

    @Test
    fun `formatRemainingTime formats across granularities`() {
        assertEquals("less than a minute", formatRemainingTime(remainingBytes = 1_000, bytesPerSecond = 100.0))
        assertEquals("2 minutes", formatRemainingTime(remainingBytes = 12_000, bytesPerSecond = 100.0))
        assertEquals("1 minute", formatRemainingTime(remainingBytes = 6_000, bytesPerSecond = 100.0))
        assertEquals("1 hour", formatRemainingTime(remainingBytes = 360_000, bytesPerSecond = 100.0))
        assertEquals("1 hour 5 minutes", formatRemainingTime(remainingBytes = 390_000, bytesPerSecond = 100.0))
    }

    @Test
    fun `formatByteSize picks the right unit`() {
        assertEquals("512 B", formatByteSize(512))
        assertEquals("1.0 KB", formatByteSize(1024))
        assertEquals("1.5 KB", formatByteSize(1536))
        assertEquals("2.0 MB", formatByteSize(2 * 1024 * 1024))
        assertEquals("1.0 GB", formatByteSize(1024L * 1024 * 1024))
    }
}
