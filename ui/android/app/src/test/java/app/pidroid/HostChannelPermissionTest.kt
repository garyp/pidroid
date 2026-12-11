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
    fun answerIsBlockedOnlyWhenAndroidWillNotAskAgain() {
        assertEquals("granted", HostChannel.permissionAnswer(granted = true, showRationale = false))
        assertEquals("granted", HostChannel.permissionAnswer(granted = true, showRationale = true))
        assertEquals("denied", HostChannel.permissionAnswer(granted = false, showRationale = true))
        assertEquals("blocked", HostChannel.permissionAnswer(granted = false, showRationale = false))
    }
}
