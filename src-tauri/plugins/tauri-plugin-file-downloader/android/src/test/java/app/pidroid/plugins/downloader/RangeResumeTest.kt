package app.pidroid.plugins.downloader

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RangeResumeTest {
    @Test
    fun `no resume state produces no headers`() {
        assertEquals(emptyMap<String, String>(), buildResumeHeaders(null))
    }

    @Test
    fun `zero bytes downloaded produces no headers`() {
        assertEquals(emptyMap<String, String>(), buildResumeHeaders(ResumeState(0, "etag-1")))
    }

    @Test
    fun `partial bytes with a validator sends both Range and If-Range`() {
        val headers = buildResumeHeaders(ResumeState(12345, "etag-1"))
        assertEquals("bytes=12345-", headers["Range"])
        assertEquals("etag-1", headers["If-Range"])
    }

    @Test
    fun `partial bytes with no validator sends Range only`() {
        val headers = buildResumeHeaders(ResumeState(500, null))
        assertEquals("bytes=500-", headers["Range"])
        assertTrue(!headers.containsKey("If-Range"))
    }

    @Test
    fun `206 while requesting resume is interpreted as RESUMED`() {
        assertEquals(ResumeOutcome.RESUMED, interpretResumeResponse(206, requestedResume = true))
    }

    @Test
    fun `200 while requesting resume is interpreted as FRESH_DOWNLOAD (validator mismatch or no range support)`() {
        assertEquals(ResumeOutcome.FRESH_DOWNLOAD, interpretResumeResponse(200, requestedResume = true))
    }

    @Test
    fun `200 for an ordinary (non-resuming) request is FRESH_DOWNLOAD`() {
        assertEquals(ResumeOutcome.FRESH_DOWNLOAD, interpretResumeResponse(200, requestedResume = false))
    }

    @Test
    fun `206 without having requested resume is still treated as FRESH_DOWNLOAD (defensive — should not happen)`() {
        assertEquals(ResumeOutcome.FRESH_DOWNLOAD, interpretResumeResponse(206, requestedResume = false))
    }
}
