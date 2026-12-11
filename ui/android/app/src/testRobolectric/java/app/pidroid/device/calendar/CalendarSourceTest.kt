package app.pidroid.device.calendar

import android.content.Context
import android.provider.CalendarContract
import androidx.test.core.app.ApplicationProvider
import java.time.Instant
import java.time.ZoneId
import java.time.ZoneOffset
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner

/**
 * `CalendarSource`'s `events` op end to end over [FakeCalendarProvider]: the `limit` cut (P14)
 * and the byte stop measured with Android's own `org.json` (P19, H14), which plain JVM tests
 * cannot run (`org.json` is a stub there).
 */
@RunWith(RobolectricTestRunner::class)
class CalendarSourceTest {
    private lateinit var ctx: Context
    private lateinit var zone: () -> ZoneId

    @Before
    fun setUp() {
        ctx = ApplicationProvider.getApplicationContext()
        Robolectric.setupContentProvider(FakeCalendarProvider::class.java, CalendarContract.AUTHORITY)
        FakeCalendarProvider.calendars = listOf(mapOf("_id" to 1L, "visible" to 1L, "sync_events" to 1L))
        zone = CalendarSource.zone
        CalendarSource.zone = { ZoneOffset.UTC }
    }

    @After
    fun tearDown() {
        CalendarSource.zone = zone
        FakeCalendarProvider.instances = emptyList()
        FakeCalendarProvider.calendars = emptyList()
    }

    /** Occurrence [i] of calendar 1: one hour at 08:00 UTC on January [i] 2027 (wrapping by month length). */
    private fun row(i: Int, description: String = "Room $i"): Map<String, Any?> {
        val begin = Instant.parse("2027-01-01T08:00:00Z").toEpochMilli() + (i % 31) * 86_400_000L + (i / 31) * 60_000L
        return mapOf(
            "_id" to 9000L + i, "event_id" to i.toLong(), "calendar_id" to 1L,
            "begin" to begin, "end" to begin + 3_600_000L, "allDay" to 0L,
            "eventTimezone" to "UTC", "title" to "Event $i", "description" to description,
        )
    }

    private fun january(limit: Int): JSONObject = CalendarSource.run(
        ctx,
        "events",
        JSONObject().put("from", "2027-01-01").put("to", "2027-01-31").put("calendars", JSONArray(listOf("1"))).put("limit", limit),
        foreground = false,
    )

    /** P14 (was the device test `limit_sets_truncated`): `limit: 2` over 3 occurrences gives 2 and `truncated`. */
    @Test
    fun limit_sets_truncated() {
        FakeCalendarProvider.instances = (1..3).map { row(it) }
        val cut = january(limit = 2)
        assertEquals(cut.toString(), 2, cut.getJSONArray("events").length())
        assertTrue(cut.getBoolean("truncated"))
        val whole = january(limit = 200)
        assertEquals(3, whole.getJSONArray("events").length())
        assertFalse(whole.getBoolean("truncated"))
        assertEquals(0, whole.getJSONArray("notes").length())
    }

    /**
     * H14: descriptions full of `/`, which `JSONObject` writes as `\/`. The reply stops below the
     * cap with `truncated`, where counting `JsonOut`'s text (`/` unescaped) would have taken more
     * entries and sent a reply over the cap.
     */
    @Test
    fun slashes_counted_as_sent() {
        val description = "/".repeat(10_000)
        FakeCalendarProvider.instances = (1..200).map { row(it, description) }
        val reply = january(limit = 200)
        val sent = reply.toString()
        assertTrue("org.json escapes /", sent.contains("\\/\\/"))
        val bytes = sent.toByteArray(Charsets.UTF_8).size
        assertTrue("reply is $bytes bytes", bytes <= CalendarSource.REPLY_BYTES - CalendarQuery.NOTES_ROOM)
        assertTrue(reply.getBoolean("truncated"))
        val kept = reply.getJSONArray("events").length()
        assertTrue("kept $kept", kept in 1 until 200)

        // The same entries measured as JsonOut writes them (`/` unescaped): more fit, and sent they overflow.
        val mapped = FakeCalendarProvider.instances.map {
            JsCalendarMapper.event(it, emptyList(), emptyList(), emptyList(), CalendarSource.EXCLUDE)
        }
        val base = """{"events":[],"truncated":false,"notes":[]}""".length
        val (byJsonOut, _) = CalendarQuery.fill(mapped, 200, base, CalendarSource.REPLY_BYTES) {
            JsonOut.write(it).toByteArray(Charsets.UTF_8).size
        }
        assertTrue("JsonOut-sized ${byJsonOut.size} vs kept $kept", byJsonOut.size > kept)
        val overflow = JSONObject().put("events", JSONArray(byJsonOut.map { JSONObject(it) }))
            .put("truncated", true).put("notes", JSONArray()).toString()
        assertTrue(overflow.toByteArray(Charsets.UTF_8).size > CalendarSource.REPLY_BYTES)
    }
}
