package app.pidroid.lifecycle

import android.app.ApplicationExitInfo.REASON_OTHER
import android.app.ApplicationExitInfo.REASON_SIGNALED
import android.app.ApplicationExitInfo.REASON_USER_REQUESTED
import org.junit.Assert.assertEquals
import org.junit.Test

class UserStopTest {
    @Test
    fun newestUserRequestedNewerThanLastSeenPauses() {
        val records = listOf(ExitRecord(REASON_SIGNALED, 100), ExitRecord(REASON_USER_REQUESTED, 200))
        assertEquals(true to 200L, UserStop.decide(records, lastSeenMs = 150, pausedNow = false))
    }

    @Test
    fun alreadySeenRecordKeepsPausedNow() {
        val records = listOf(ExitRecord(REASON_USER_REQUESTED, 200))
        assertEquals(false to 200L, UserStop.decide(records, lastSeenMs = 200, pausedNow = false))
        assertEquals(true to 200L, UserStop.decide(records, lastSeenMs = 200, pausedNow = true))
    }

    @Test
    fun newestSignaledAfterOlderUserRequestedKeepsPausedNow() {
        val records = listOf(ExitRecord(REASON_SIGNALED, 300), ExitRecord(REASON_USER_REQUESTED, 200))
        assertEquals(false to 300L, UserStop.decide(records, lastSeenMs = 100, pausedNow = false))
        assertEquals(true to 300L, UserStop.decide(records, lastSeenMs = 100, pausedNow = true))
    }

    @Test
    fun emptyKeepsPausedNow() {
        assertEquals(false to 50L, UserStop.decide(emptyList(), lastSeenMs = 50, pausedNow = false))
        assertEquals(true to 50L, UserStop.decide(emptyList(), lastSeenMs = 50, pausedNow = true))
    }

    @Test
    fun recentsSwipeIsNotAUserStop() {
        // A swipe from Recents is recorded as REASON_USER_REQUESTED with "remove task".
        val swipe = listOf(ExitRecord(REASON_USER_REQUESTED, 200, "remove task"))
        assertEquals(false to 100L, UserStop.decide(swipe, lastSeenMs = 100, pausedNow = false))
        val stopThenSwipe = listOf(
            ExitRecord(REASON_USER_REQUESTED, 150, "stop"),
            ExitRecord(REASON_USER_REQUESTED, 200, "remove task"),
        )
        assertEquals(true to 150L, UserStop.decide(stopThenSwipe, lastSeenMs = 100, pausedNow = false))
        assertEquals(false to 150L, UserStop.decide(stopThenSwipe, lastSeenMs = 150, pausedNow = false))
    }

    @Test
    fun forceStoppedStartPauses() {
        // ApplicationStartInfo.wasForceStopped(): pauses even with no exit record, or an old one.
        assertEquals(true to 50L, UserStop.decide(emptyList(), lastSeenMs = 50, pausedNow = false, forceStopped = true))
        val seen = listOf(ExitRecord(REASON_SIGNALED, 200))
        assertEquals(true to 200L, UserStop.decide(seen, lastSeenMs = 200, pausedNow = false, forceStopped = true))
        // A newer record is still marked seen.
        val newer = listOf(ExitRecord(REASON_SIGNALED, 300))
        assertEquals(true to 300L, UserStop.decide(newer, lastSeenMs = 200, pausedNow = false, forceStopped = true))
        // Without it, the exit-reason rule alone decides.
        assertEquals(false to 300L, UserStop.decide(newer, lastSeenMs = 200, pausedNow = false, forceStopped = false))
    }
    @Test
    fun childProcessExitsDoNotHideTheAppsStop() {
        // A Stop kills the isolated runtime child (and other child processes) too; their exit
        // records can be newer than the app process's REASON_USER_REQUESTED one (seen on the
        // emulator: reason 13, "isolated not needed"). Only the app's main process counts.
        val app = "app.pidroid"
        val records = listOf(
            ExitRecord(REASON_USER_REQUESTED, 200, "stop", processName = app),
            ExitRecord(REASON_OTHER, 210, "isolated not needed", processName = "$app:runtime"),
            ExitRecord(REASON_SIGNALED, 205, null, processName = "$app:codemode"),
        )
        assertEquals(true to 200L, UserStop.decide(records, lastSeenMs = 100, pausedNow = false, mainProcess = app))
        // A child's exit alone is never a new app exit.
        val childOnly = listOf(ExitRecord(REASON_OTHER, 300, null, processName = "$app:runtime"))
        assertEquals(false to 100L, UserStop.decide(childOnly, lastSeenMs = 100, pausedNow = false, mainProcess = app))
    }

    @Test
    fun unreadableStartRecordsReadAsNull() {
        assertEquals(true, UserStop.readOrNull { true })
        assertEquals(null, UserStop.readOrNull<Boolean> { throw IllegalStateException("bad parcel") })
    }
}
