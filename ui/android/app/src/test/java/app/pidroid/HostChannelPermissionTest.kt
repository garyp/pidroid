package app.pidroid

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Settings → Device access's host side (Phase 6b Task 10, P21): which names may be asked, and the answer. */
class HostChannelPermissionTest {
    private val manifest = arrayOf(
        "android.permission.INTERNET",
        "android.permission.POST_NOTIFICATIONS",
        "android.permission.READ_CALENDAR",
    )

    @Test
    fun onlyRequestedPermissionsAreKnown() {
        assertTrue(HostChannel.isRequested(manifest, "android.permission.READ_CALENDAR"))
        // Not in the manifest: refused before Android is asked.
        assertFalse(HostChannel.isRequested(manifest, "android.permission.WRITE_CALENDAR"))
        assertFalse(HostChannel.isRequested(manifest, "android.permission.read_calendar"))
        assertFalse(HostChannel.isRequested(manifest, ""))
        // A package that requests nothing (PackageInfo.requestedPermissions is null).
        assertFalse(HostChannel.isRequested(null, "android.permission.READ_CALENDAR"))
        assertEquals("Unknown permission.", HostChannel.UNKNOWN_PERMISSION)
    }

    @Test
    fun answerIsBlockedOnlyAfterASecondDenial() {
        assertEquals("granted", HostChannel.permissionAnswer(granted = true, rationaleBefore = false, rationaleAfter = false))
        assertEquals("granted", HostChannel.permissionAnswer(granted = true, rationaleBefore = true, rationaleAfter = false))
        // The first denial: no rationale before, one after.
        assertEquals("denied", HostChannel.permissionAnswer(granted = false, rationaleBefore = false, rationaleAfter = true))
        // A first dialog swiped away: no rationale before or after. Android may well ask again.
        assertEquals("denied", HostChannel.permissionAnswer(granted = false, rationaleBefore = false, rationaleAfter = false))
        // Denied once before and denied again: Android will not ask again.
        assertEquals("blocked", HostChannel.permissionAnswer(granted = false, rationaleBefore = true, rationaleAfter = false))
        assertEquals("denied", HostChannel.permissionAnswer(granted = false, rationaleBefore = true, rationaleAfter = true))
    }
}
