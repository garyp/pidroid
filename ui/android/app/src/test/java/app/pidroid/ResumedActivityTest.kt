package app.pidroid

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ResumedActivityTest {
    @Test
    fun runsWithinTimeout() {
        assertTrue(runClaimed({ Thread(it).start() }, 2_000) { true })
    }

    /** A stalled main thread: the caller times out and claims, so the late runnable never starts. */
    @Test
    fun lateRunnableDoesNotStartAfterTimeout() {
        val stall = CountDownLatch(1)
        val ran = AtomicInteger()
        val finished = CountDownLatch(1)
        val ok = runClaimed({ r ->
            Thread {
                stall.await()
                r.run()
                finished.countDown()
            }.start()
        }, 50) { ran.incrementAndGet(); true }
        assertFalse(ok)
        stall.countDown()
        assertTrue(finished.await(2, TimeUnit.SECONDS))
        assertEquals(0, ran.get())
    }

    /** The runnable claimed before the timeout: the caller waits for its result. */
    @Test
    fun claimedRunnableIsWaitedFor() {
        val ok = runClaimed({ r -> Thread(r).start() }, 10) {
            Thread.sleep(200)
            true
        }
        assertTrue(ok)
    }
}
