package app.pidroid.device

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Kotlin counts as Rust's `chars()` does: whatever Rust accepts, Kotlin accepts. */
class DeviceLimitsTest {
    private val emoji = "😀" // U+1F600: one code point, two UTF-16 units

    @Test
    fun titlesCountCodePoints() {
        val atLimit = emoji.repeat(100)
        assertEquals(200, atLimit.length)
        assertEquals(100, DeviceLimits.chars(atLimit))
        assertTrue(DeviceLimits.titleFits(atLimit))
        assertTrue(DeviceLimits.notifyTitleOk(atLimit))
        assertFalse(DeviceLimits.titleFits(atLimit + "a"))
        assertTrue(DeviceLimits.titleFits("t".repeat(100)))
        assertFalse(DeviceLimits.titleFits("t".repeat(101)))
    }

    @Test
    fun notifyTextCountsCodePoints() {
        val atLimit = emoji.repeat(1_000)
        assertTrue(DeviceLimits.notifyTextFits(atLimit))
        assertFalse(DeviceLimits.notifyTextFits(atLimit + emoji))
    }

    @Test
    fun shareTextCountsUtf8Bytes() {
        // 4 UTF-8 bytes each: 25,600 emoji are exactly 100 KiB.
        val atLimit = emoji.repeat(25_600)
        assertTrue(DeviceLimits.shareTextFits(atLimit))
        assertFalse(DeviceLimits.shareTextFits(atLimit + "a"))
    }

    @Test
    fun titlesCannotPoseAsPidroid() {
        assertFalse(DeviceLimits.notifyTitleOk("PiDroid asks: write"))
        assertFalse(DeviceLimits.notifyTitleOk("  pidroid"))
        assertFalse(DeviceLimits.notifyTitleOk(" "))
        assertTrue(DeviceLimits.notifyTitleOk("PiDroi"))
    }

    @Test
    fun aLinkShowsWholeUpToAnExpandedNotificationAndThenSaysItsLength() {
        val whole = "https://example.com/" + "a".repeat(DeviceProvider.MAX_LINK_TEXT_CHARS - 20)
        assertEquals(whole, DeviceProvider.linkText(whole))
        assertEquals("$whole… (4001 characters)", DeviceProvider.linkText(whole + "b"))
        // Never half of a surrogate pair.
        val split = whole.dropLast(1) + emoji
        assertEquals("${whole.dropLast(1)}… (4000 characters)", DeviceProvider.linkText(split))
    }
}
