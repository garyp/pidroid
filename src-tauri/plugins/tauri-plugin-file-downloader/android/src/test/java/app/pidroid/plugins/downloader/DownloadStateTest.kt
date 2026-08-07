package app.pidroid.plugins.downloader

import okhttp3.Call
import okhttp3.Callback
import okhttp3.Request
import okhttp3.Response
import okio.Timeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Unit tests for `DownloadState` — the per-download state machine
 * `DownloadEngine`'s whole concurrency argument rests on.
 *
 * This logic needed four rounds of review to get right and had no automated
 * coverage at all; the bugs it kept producing were not subtle arithmetic
 * errors but state-machine mistakes (a stale attempt writing over a newer
 * one's state, a CANCEL being re-interpreted as an ABORT), all of which are
 * expressible as plain assertions here. `DownloadState` is a pure JVM state
 * machine — no Android framework types, just a nullable `okhttp3.Call` it
 * calls `.cancel()` on — so it needs neither an emulator nor Robolectric.
 *
 * The `Call` is a hand-written fake rather than a real OkHttp call
 * specifically so the tests can assert that cancellation actually reached
 * the socket (`cancelCount`), which is half of what these stop paths are
 * for.
 */
class DownloadStateTest {

    private class FakeCall : Call {
        @Volatile var cancelCount = 0
        private val req = Request.Builder().url("https://example.invalid/file.bin").build()

        override fun cancel() {
            cancelCount++
        }

        override fun isCanceled(): Boolean = cancelCount > 0
        override fun request(): Request = req
        override fun timeout(): Timeout = Timeout.NONE
        override fun clone(): Call = this
        override fun isExecuted(): Boolean = false
        override fun execute(): Response = throw UnsupportedOperationException("not used in these tests")
        override fun enqueue(responseCallback: Callback) = throw UnsupportedOperationException("not used in these tests")
    }

    // --- Invariant 1: one attempt slot per download -------------------------

    @Test
    fun `beginAttempt is exclusive until the slot is released`() {
        val state = DownloadState()

        val first = state.beginAttempt()
        assertNotNull("the first attempt must get the slot", first)
        assertTrue(state.hasAttemptInFlight)

        assertNull("a second attempt must be refused while the first holds the slot", state.beginAttempt())
        assertNull("...and refused every time, not just once", state.beginAttempt())

        state.finishAttempt(first!!)
        assertFalse(state.hasAttemptInFlight)

        val second = state.beginAttempt()
        assertNotNull("the slot must be reusable once released", second)
    }

    @Test
    fun `a stale attempt cannot release a newer attempt's slot`() {
        val state = DownloadState()
        val first = state.beginAttempt()!!
        state.finishAttempt(first)
        val second = state.beginAttempt()!!

        // The superseded attempt's callback unwinding late must not hand the
        // slot away from the attempt that legitimately owns it now.
        state.finishAttempt(first)

        assertTrue("the newer attempt must still hold the slot", state.hasAttemptInFlight)
        assertNull("...so no third attempt can start", state.beginAttempt())

        state.finishAttempt(second)
        assertFalse(state.hasAttemptInFlight)
    }

    @Test
    fun `beginAttempt is refused after terminate`() {
        val state = DownloadState()
        state.terminate()
        assertNull("a cancelled download must never start another attempt", state.beginAttempt())
    }

    // --- Invariant 2: monotone attempt identity -----------------------------

    @Test
    fun `attempt seq is strictly increasing and supersession is permanent`() {
        val state = DownloadState()

        val first = state.beginAttempt()!!
        state.finishAttempt(first)
        val second = state.beginAttempt()!!
        state.finishAttempt(second)
        val third = state.beginAttempt()!!

        assertTrue("seq must strictly increase", first.seq < second.seq && second.seq < third.seq)
        assertFalse(state.isCurrent(first))
        assertFalse(state.isCurrent(second))
        assertTrue(state.isCurrent(third))

        // Once superseded, always superseded -- the signal must not flip back
        // when the newer attempt finishes and the slot empties. This is the
        // exact property the old nullable `activeCalls[id]` check lacked.
        state.finishAttempt(third)
        assertFalse("supersession must not be undone by the slot emptying", state.isCurrent(first))
        assertTrue(state.isCurrent(third))
    }

    @Test
    fun `a superseded attempt is told to discard, never to preserve`() {
        val state = DownloadState()
        val first = state.beginAttempt()!!
        assertNull("a healthy current attempt carries on", state.stopActionFor(first))

        state.finishAttempt(first)
        val second = state.beginAttempt()!!

        assertEquals(
            "a superseded attempt must write nothing at all",
            StopAction.DISCARD,
            state.stopActionFor(first),
        )
        assertNull("...while the current attempt is unaffected", state.stopActionFor(second))
    }

    @Test
    fun `a terminated download discards even for its current attempt`() {
        val state = DownloadState()
        val attempt = state.beginAttempt()!!
        state.terminate()
        assertEquals(StopAction.DISCARD, state.stopActionFor(attempt))
    }

    // --- Stop reasons are per-attempt, and CANCEL is absorbing --------------

    @Test
    fun `ABORT preserves progress and CANCEL discards it`() {
        val aborted = DownloadState()
        val abortedAttempt = aborted.beginAttempt()!!
        aborted.stopCurrentAttempt(StopReason.ABORT)
        assertEquals(StopAction.PRESERVE, aborted.stopActionFor(abortedAttempt))

        val cancelled = DownloadState()
        val cancelledAttempt = cancelled.beginAttempt()!!
        cancelled.stopCurrentAttempt(StopReason.CANCEL)
        assertEquals(StopAction.DISCARD, cancelled.stopActionFor(cancelledAttempt))
    }

    @Test
    fun `a CANCEL is never downgraded to an ABORT`() {
        // forceRestart (CANCEL) racing an onStopJob (ABORT) on the same
        // attempt: the temp file and resume state are already discarded, so
        // the ABORT must not turn this back into a progress-preserving stop.
        val state = DownloadState()
        val attempt = state.beginAttempt()!!

        state.stopCurrentAttempt(StopReason.CANCEL)
        state.stopCurrentAttempt(StopReason.ABORT)

        assertEquals(StopReason.CANCEL, attempt.stopReason)
        assertEquals(StopAction.DISCARD, state.stopActionFor(attempt))
    }

    @Test
    fun `an ABORT is upgraded by a later CANCEL`() {
        val state = DownloadState()
        val attempt = state.beginAttempt()!!

        state.stopCurrentAttempt(StopReason.ABORT)
        state.stopCurrentAttempt(StopReason.CANCEL)

        assertEquals(StopReason.CANCEL, attempt.stopReason)
        assertEquals(StopAction.DISCARD, state.stopActionFor(attempt))
    }

    @Test
    fun `a stop reason belongs to its own attempt, not to the download`() {
        val state = DownloadState()
        val first = state.beginAttempt()!!
        state.stopCurrentAttempt(StopReason.ABORT)
        state.finishAttempt(first)

        val second = state.beginAttempt()!!

        assertEquals("the first attempt keeps its own stop reason", StopReason.ABORT, first.stopReason)
        assertNull("the new attempt starts clean -- no shared flag to inherit", second.stopReason)
        assertNull("...and is not treated as stopped", state.stopActionFor(second))
    }

    @Test
    fun `stopCurrentAttempt reports whether there was anything to stop`() {
        val state = DownloadState()
        assertFalse("nothing in flight", state.stopCurrentAttempt(StopReason.ABORT))

        val attempt = state.beginAttempt()!!
        assertTrue(state.stopCurrentAttempt(StopReason.ABORT))

        state.finishAttempt(attempt)
        assertFalse("the slot is empty again", state.stopCurrentAttempt(StopReason.ABORT))
    }

    // --- publishCall: the pre-network stop window ---------------------------

    @Test
    fun `publishCall is declined when a stop already landed, and the call is never adopted`() {
        val state = DownloadState()
        val attempt = state.beginAttempt()!!
        val call = FakeCall()

        // Stop lands while the request is still being built (the mkdirs /
        // truncate window in runAttempt).
        state.stopCurrentAttempt(StopReason.ABORT)

        assertFalse("the attempt must not reach the network", state.publishCall(attempt, call))
        assertNull("...and the call must not be adopted", attempt.call)
        assertEquals("nothing to cancel -- it was never enqueued", 0, call.cancelCount)
    }

    @Test
    fun `publishCall is declined after terminate`() {
        val state = DownloadState()
        val attempt = state.beginAttempt()!!
        state.terminate()
        assertFalse(state.publishCall(attempt, FakeCall()))
    }

    @Test
    fun `a stop arriving after publishCall cancels the socket`() {
        val state = DownloadState()
        val attempt = state.beginAttempt()!!
        val call = FakeCall()

        assertTrue(state.publishCall(attempt, call))
        assertSame(call, attempt.call)
        assertEquals(0, call.cancelCount)

        state.stopCurrentAttempt(StopReason.ABORT)
        assertEquals("the in-flight call must actually be cancelled", 1, call.cancelCount)
    }

    @Test
    fun `terminate cancels the in-flight call`() {
        val state = DownloadState()
        val attempt = state.beginAttempt()!!
        val call = FakeCall()
        state.publishCall(attempt, call)

        state.terminate()

        assertEquals(1, call.cancelCount)
        assertEquals(StopReason.CANCEL, attempt.stopReason)
        assertTrue(state.terminated)
    }

    // --- Phase transitions --------------------------------------------------

    @Test
    fun `compareAndSetPhase only fires on an exact match`() {
        val state = DownloadState()
        assertEquals(TransferPhase.NOT_ATTEMPTED, state.phase)

        assertFalse(
            "must not fire when the phase is something else",
            state.compareAndSetPhase(TransferPhase.RUNNING, TransferPhase.NOT_ATTEMPTED),
        )

        state.setPhase(TransferPhase.RUNNING)
        assertTrue(state.compareAndSetPhase(TransferPhase.RUNNING, TransferPhase.NOT_ATTEMPTED))
        assertEquals(TransferPhase.NOT_ATTEMPTED, state.phase)
    }

    @Test
    fun `a just-completed download is not dragged back by a late abort's CAS`() {
        // The New-Breakage-6 race, as a test: abortAttempt demotes only a
        // phase that is still exactly RUNNING.
        val state = DownloadState()
        state.setPhase(TransferPhase.RUNNING)
        assertTrue(state.markComplete(CompletedRecord("/downloads/model.gguf", 42L)))

        assertFalse(state.compareAndSetPhase(TransferPhase.RUNNING, TransferPhase.NOT_ATTEMPTED))
        assertEquals(TransferPhase.COMPLETE, state.phase)
    }

    @Test
    fun `requeueIfIdle refuses while an attempt is in flight`() {
        val state = DownloadState()
        val attempt = state.beginAttempt()!!
        state.setPhase(TransferPhase.RUNNING)

        assertFalse("forceResume must not reset the phase mid-transfer", state.requeueIfIdle())
        assertEquals(TransferPhase.RUNNING, state.phase)

        state.finishAttempt(attempt)
        assertTrue(state.requeueIfIdle())
        assertEquals(TransferPhase.NOT_ATTEMPTED, state.phase)
    }

    // --- Completion ---------------------------------------------------------

    @Test
    fun `markComplete records the file and is refused after terminate`() {
        val completing = DownloadState()
        val record = CompletedRecord("/downloads/model.gguf", 1234L)
        assertTrue(completing.markComplete(record))
        assertEquals(TransferPhase.COMPLETE, completing.phase)
        assertEquals(record, completing.completed)
        assertEquals(1234L, completing.totalBytes)

        // cancelDownload winning the race against a completing rename: the
        // caller must learn it lost, so it can delete the file it just
        // renamed into place rather than resurrect a removed download.
        val cancelled = DownloadState()
        cancelled.terminate()
        assertFalse(cancelled.markComplete(record))
        assertNull(cancelled.completed)
    }

    // --- Speed sampling (notification progress/ETA, Task 2) -----------------

    @Test
    fun `resetSpeedSample zeroes the rate and sets a fresh baseline`() {
        val state = DownloadState()
        // Simulate a rate already having been established by a prior
        // attempt, so resetSpeedSample's job -- discarding it rather than
        // computing a new sample against it -- is actually exercised.
        state.recordSpeedSample(1_000_000L, 1_000L)
        state.recordSpeedSample(2_000_000L, 2_000L)
        assertTrue("a rate should be established before the reset", state.bytesPerSecond > 0.0)

        state.resetSpeedSample(bytesAlreadyWritten = 500_000L, nowMs = 50_000L)
        assertEquals(0.0, state.bytesPerSecond, 0.0)

        // The very next sample must be computed against the RESET baseline
        // (500_000 bytes at 50_000 ms), not the old one -- this is the
        // actual bug resetSpeedSample exists to prevent: a resume after an
        // arbitrarily long idle gap must not compute its first rate across
        // that whole gap.
        state.recordSpeedSample(writtenBytes = 600_000L, nowMs = 51_000L)
        // 100_000 bytes over 1 second == 100_000 B/s; bootstrap sample (no
        // prior smoothing target) so the instant rate applies directly.
        assertEquals(100_000.0, state.bytesPerSecond, 0.01)
    }

    @Test
    fun `recordSpeedSample computes the instant rate as its first (bootstrap) sample`() {
        val state = DownloadState()
        state.resetSpeedSample(bytesAlreadyWritten = 0L, nowMs = 0L)

        state.recordSpeedSample(writtenBytes = 2_000_000L, nowMs = 1_000L)

        // First sample after a reset has no prior rate to smooth against
        // (bytesPerSecond starts at 0.0), so it must be exactly the instant
        // rate: 2_000_000 bytes / 1 second.
        assertEquals(2_000_000.0, state.bytesPerSecond, 0.01)
    }

    @Test
    fun `recordSpeedSample smooths subsequent samples 30 percent new, 70 percent previous`() {
        val state = DownloadState()
        state.resetSpeedSample(bytesAlreadyWritten = 0L, nowMs = 0L)
        state.recordSpeedSample(writtenBytes = 1_000_000L, nowMs = 1_000L) // bootstrap: rate = 1_000_000

        // Second sample: a much faster 4_000_000 B/s instant rate. The
        // smoothed result must land between the previous rate and the new
        // instant rate, specifically at 0.3 * instant + 0.7 * previous --
        // never simply overwritten by the new instant rate.
        state.recordSpeedSample(writtenBytes = 5_000_000L, nowMs = 2_000L) // instant = 4_000_000
        val expected = 0.3 * 4_000_000.0 + 0.7 * 1_000_000.0 // == 1_900_000.0
        assertEquals(expected, state.bytesPerSecond, 0.01)
    }

    @Test
    fun `recordSpeedSample with zero or negative elapsed time is a rate no-op but still advances the baseline`() {
        val state = DownloadState()
        state.resetSpeedSample(bytesAlreadyWritten = 0L, nowMs = 1_000L)
        state.recordSpeedSample(writtenBytes = 1_000_000L, nowMs = 2_000L) // establishes a real rate
        val rateBeforeClockOddity = state.bytesPerSecond
        assertTrue(rateBeforeClockOddity > 0.0)

        // A sample with a timestamp that doesn't advance (or goes
        // backwards) relative to the last one must not corrupt the rate
        // with a divide-by-zero-adjacent computation -- it's a no-op for
        // bytesPerSecond, but the baseline still advances so a LATER,
        // properly-ordered sample isn't computed against a stale timestamp.
        state.recordSpeedSample(writtenBytes = 1_500_000L, nowMs = 2_000L) // same nowMs -- elapsed == 0
        assertEquals(
            "a same-timestamp sample must not change the established rate",
            rateBeforeClockOddity,
            state.bytesPerSecond,
            0.01,
        )

        // Confirm the baseline actually advanced: a subsequent sample one
        // real second later computes its rate against the just-recorded
        // 1_500_000-byte baseline, not the earlier 1_000_000-byte one.
        state.recordSpeedSample(writtenBytes = 1_600_000L, nowMs = 3_000L) // instant = 100_000 over 1s
        val expected = 0.3 * 100_000.0 + 0.7 * rateBeforeClockOddity
        assertEquals(expected, state.bytesPerSecond, 0.01)
    }
}
