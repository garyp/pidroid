package app.pidroid

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Whether a launch opens What's new: only the first one of a version that arrived by an update. */
class WhatsNewTest {
    @Test
    fun aSeenVersionStaysClosed() {
        assertFalse(WhatsNew.shouldShow("2.1.0", "2.1.0", firstInstall = 1, lastUpdate = 2))
    }

    @Test
    fun anotherVersionOpens() {
        assertTrue(WhatsNew.shouldShow("2.0.0", "2.1.0", firstInstall = 1, lastUpdate = 2))
    }

    @Test
    fun withNoneSeenOnlyAnUpdateOpens() {
        assertTrue(WhatsNew.shouldShow(null, "2.1.0", firstInstall = 1, lastUpdate = 2))
        assertFalse(WhatsNew.shouldShow(null, "2.1.0", firstInstall = 1, lastUpdate = 1))
    }
}
