package app.pidroid.lifecycle

import org.junit.Assert.assertEquals
import org.junit.Test

class BackstopDelayTest {
    private val heartbeat = 60_000L

    @Test
    fun firstBootWaitsOneHeartbeat() {
        assertEquals(heartbeat, backstopDelayMs(heartbeat, 0))
    }

    @Test
    fun doublesPerUnsettledBootInARow() {
        assertEquals(120_000L, backstopDelayMs(heartbeat, 1))
        assertEquals(240_000L, backstopDelayMs(heartbeat, 2))
        assertEquals(1_920_000L, backstopDelayMs(heartbeat, 5))
    }

    @Test
    fun cappedAtOneHour() {
        assertEquals(BACKSTOP_MAX_MS, backstopDelayMs(heartbeat, 6))
        assertEquals(BACKSTOP_MAX_MS, backstopDelayMs(heartbeat, 1_000))
        assertEquals(BACKSTOP_MAX_MS, backstopDelayMs(heartbeat, Int.MAX_VALUE))
    }

    @Test
    fun oddInputsStaySane() {
        assertEquals(0L, backstopDelayMs(-5, 3))
        assertEquals(heartbeat, backstopDelayMs(heartbeat, -1))
    }
}
