package app.pidroid.plugins.downloader

import org.junit.Assert.assertEquals
import org.junit.Test

class ClassificationTest {
    @Test
    fun `COMPLETE is always complete regardless of network`() {
        for (metered in MeteredAvailability.entries) {
            for (allow in listOf(true, false)) {
                assertEquals("complete", classify(TransferPhase.COMPLETE, allow, metered))
            }
        }
    }

    @Test
    fun `PERMANENT_FAILURE is always failed regardless of network`() {
        for (metered in MeteredAvailability.entries) {
            for (allow in listOf(true, false)) {
                assertEquals("failed", classify(TransferPhase.PERMANENT_FAILURE, allow, metered))
            }
        }
    }

    @Test
    fun `RUNNING is always running regardless of network`() {
        for (metered in MeteredAvailability.entries) {
            for (allow in listOf(true, false)) {
                assertEquals("running", classify(TransferPhase.RUNNING, allow, metered))
            }
        }
    }

    @Test
    fun `NOT_ATTEMPTED with no network is blocked_no_network regardless of allowMetered`() {
        assertEquals("blocked_no_network", classify(TransferPhase.NOT_ATTEMPTED, true, MeteredAvailability.NO_NETWORK))
        assertEquals("blocked_no_network", classify(TransferPhase.NOT_ATTEMPTED, false, MeteredAvailability.NO_NETWORK))
    }

    @Test
    fun `FAILED_ATTEMPT with no network is blocked_no_network regardless of allowMetered`() {
        assertEquals("blocked_no_network", classify(TransferPhase.FAILED_ATTEMPT, true, MeteredAvailability.NO_NETWORK))
        assertEquals("blocked_no_network", classify(TransferPhase.FAILED_ATTEMPT, false, MeteredAvailability.NO_NETWORK))
    }

    @Test
    fun `metered-only network blocks a request that disallows metered`() {
        assertEquals("blocked_metered", classify(TransferPhase.NOT_ATTEMPTED, false, MeteredAvailability.METERED_ONLY))
        assertEquals("blocked_metered", classify(TransferPhase.FAILED_ATTEMPT, false, MeteredAvailability.METERED_ONLY))
    }

    @Test
    fun `metered-only network with allowMetered=true is queued when not yet attempted`() {
        assertEquals("queued", classify(TransferPhase.NOT_ATTEMPTED, true, MeteredAvailability.METERED_ONLY))
    }

    @Test
    fun `metered-only network with allowMetered=true is retrying after a failed attempt`() {
        assertEquals("retrying", classify(TransferPhase.FAILED_ATTEMPT, true, MeteredAvailability.METERED_ONLY))
    }

    @Test
    fun `unmetered available is queued when not yet attempted, regardless of allowMetered`() {
        assertEquals("queued", classify(TransferPhase.NOT_ATTEMPTED, true, MeteredAvailability.UNMETERED_AVAILABLE))
        assertEquals("queued", classify(TransferPhase.NOT_ATTEMPTED, false, MeteredAvailability.UNMETERED_AVAILABLE))
    }

    @Test
    fun `unmetered available is retrying after a failed attempt, regardless of allowMetered`() {
        assertEquals("retrying", classify(TransferPhase.FAILED_ATTEMPT, true, MeteredAvailability.UNMETERED_AVAILABLE))
        assertEquals("retrying", classify(TransferPhase.FAILED_ATTEMPT, false, MeteredAvailability.UNMETERED_AVAILABLE))
    }
}
