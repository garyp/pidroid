package app.pidroid.lifecycle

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
}
