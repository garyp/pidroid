package app.pidroid.notify

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AwakeReceiverTest {
    @Test
    fun lockedDeviceDoesNotKeepGoing() {
        var calls = 0
        assertFalse(AwakeReceiver.keepGoing(locked = true) { calls++ })
        assertEquals(0, calls)
    }

    @Test
    fun unlockedDeviceCallsKeepGoingOnce() {
        var calls = 0
        assertTrue(AwakeReceiver.keepGoing(locked = false) { calls++ })
        assertEquals(1, calls)
    }
}
