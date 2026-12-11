package app.pidroid.device.calendar

import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * `CalendarSource`'s pure parts: the time window (P12, P34), the fixed selection (H13), the
 * `LIKE` pattern (P13), the `gone`/`hidden` notes (Review Focus 2) and the reply-size stop (P19,
 * H14, Review Focus 4).
 */
class CalendarQueryTest {
    private val berlin = ZoneId.of("Europe/Berlin")
    private val auckland = ZoneId.of("Pacific/Auckland")
    private val now = Instant.parse("2027-01-05T12:00:00Z")
    private val hour = 3_600_000L

    private fun ms(utc: String): Long = Instant.parse(utc).toEpochMilli()

    @Test
    fun window_dates_inclusive() {
        // A date `from` is the start of that day in the zone; a date `to` the end of it (P12).
        val w = CalendarQuery.window("2027-01-07", "2027-01-08", berlin, now)
        assertEquals(ms("2027-01-06T23:00:00Z"), w.startMs)
        assertEquals(ms("2027-01-08T23:00:00Z"), w.endMs)
        assertEquals(LocalDate.parse("2027-01-07"), w.firstDay)
        assertEquals(LocalDate.parse("2027-01-08"), w.lastDay)
        // One day.
        val one = CalendarQuery.window("2027-01-08", "2027-01-08", auckland, now)
        assertEquals(ms("2027-01-07T11:00:00Z"), one.startMs)
        assertEquals(ms("2027-01-08T11:00:00Z"), one.endMs)
        assertEquals(one.firstDay, one.lastDay)
        // A date-time is exact, its end exclusive; a local one is in the zone.
        val local = CalendarQuery.window("2027-01-07T09:00", "2027-01-07T10:30:00", berlin, now)
        assertEquals(ms("2027-01-07T08:00:00Z"), local.startMs)
        assertEquals(ms("2027-01-07T09:30:00Z"), local.endMs)
        val at = CalendarQuery.window("2027-01-07T09:00Z", "2027-01-07T11:00+01:00", berlin, now)
        assertEquals(ms("2027-01-07T09:00:00Z"), at.startMs)
        assertEquals(ms("2027-01-07T10:00:00Z"), at.endMs)
        // 366 days is the most, counted as Rust counts it (dates inclusive).
        CalendarQuery.window("2027-01-01", "2028-01-01", berlin, now)
        for ((from, to) in listOf(
            "2027-01-01" to "2028-01-02",
            "2027-01-02" to "2027-01-01",
            "2027-01-01T00:00" to "2027-01-01T00:00",
            "2027-01-01" to "2027-01-02T00:00",
            "2027-01-01T00:00Z" to "2028-01-02T00:00:01Z",
            "x" to "2027-01-01",
        )) {
            assertThrows("$from..$to", IllegalArgumentException::class.java) { CalendarQuery.window(from, to, berlin, now) }
        }
        // One side alone is refused (Rust's `range` rule refuses it first).
        assertThrows(IllegalArgumentException::class.java) { CalendarQuery.window("2027-01-01", null, berlin, now) }
        assertThrows(IllegalArgumentException::class.java) { CalendarQuery.window(null, "2027-01-01", berlin, now) }
    }

    @Test
    fun window_widened_14h() {
        val w = CalendarQuery.window("2027-01-08", "2027-01-08", auckland, now)
        assertEquals(w.startMs - 14 * hour, w.queryBeginMs)
        assertEquals(w.endMs + 14 * hour, w.queryEndMs)
    }

    @Test
    fun search_defaults_90_days() {
        val w = CalendarQuery.window(null, null, berlin, now)
        assertEquals(now.toEpochMilli(), w.startMs)
        assertEquals(now.toEpochMilli() + 90L * 24 * hour, w.endMs)
        assertEquals(w.startMs - 14 * hour, w.queryBeginMs)
    }

    @Test
    fun like_escapes() {
        assertEquals("%50\\%\\_off\\\\%", CalendarQuery.likePattern("50%_off\\"))
        assertEquals("%Standup%", CalendarQuery.likePattern("Standup"))
    }

    @Test
    fun selection_binds_ids() {
        val (sql, args) = CalendarQuery.selection(listOf("12", "345"))
        assertEquals("calendar_id IN (?,?) AND visible = 1 AND sync_events = 1", sql)
        assertEquals(listOf("12", "345"), args.toList())
        assertFalse(sql.contains("12") || sql.contains("345"))
        val (like, likeArgs) = CalendarQuery.selection(listOf("7"), likeQuery = "a'b%")
        assertEquals(
            "calendar_id IN (?) AND visible = 1 AND sync_events = 1 AND " +
                "(title LIKE ? ESCAPE '\\' OR eventLocation LIKE ? ESCAPE '\\')",
            like,
        )
        assertEquals(listOf("7", "%a'b\\%%", "%a'b\\%%"), likeArgs.toList())
        assertFalse(like.contains("a'b"))
        // Ids are re-checked: decimal, 1 to MAX_IDS.
        for (bad in listOf(emptyList(), listOf("1 OR 1=1"), listOf("-1"), listOf(""), List(CalendarQuery.MAX_IDS + 1) { "$it" })) {
            assertThrows(IllegalArgumentException::class.java) { CalendarQuery.selection(bad) }
        }
    }

    /** Task 8 review m1: the id cap is only a sanity bound, far above the covered calendars of any real device. */
    @Test
    fun many_covered_ids_accepted() {
        assertEquals(10_000, CalendarQuery.MAX_IDS)
        val (sql, args) = CalendarQuery.selection(List(10_000) { "$it" })
        assertEquals(10_000, args.size)
        assertEquals(10_000, sql.count { it == '?' })
    }

    /** Task 8 review m3: `event` reads visible, synced calendars only, as `events` and `search` do (H13). */
    @Test
    fun event_selection_visible_and_synced() {
        val (sql, args) = CalendarQuery.eventSelection(calendarId = "4", eventId = "77")
        assertEquals("(event_id = ? OR original_id = ?) AND calendar_id = ? AND visible = 1 AND sync_events = 1", sql)
        assertEquals(listOf("77", "77", "4"), args.toList())
        assertThrows(IllegalArgumentException::class.java) { CalendarQuery.eventSelection("4 OR 1=1", "77") }
        assertThrows(IllegalArgumentException::class.java) { CalendarQuery.eventSelection("4", "") }
    }

    /** Ruling 27: the `Z` suffix of an `event` `begin` (the occurrence's `utcStart`) is that instant, in any zone. */
    @Test
    fun begin_with_z_is_that_instant_in_any_zone() {
        val want = Instant.parse("2027-01-14T08:00:00Z")
        for (zone in listOf(berlin, auckland, ZoneId.of("UTC"), ZoneId.of("America/Los_Angeles"))) {
            assertEquals("$zone", want, CalendarQuery.instant("2027-01-14T08:00:00Z", zone))
        }
        // Without it the same text is local to the zone, so the suffix is what fixes the instant.
        assertEquals(Instant.parse("2027-01-14T07:00:00Z"), CalendarQuery.instant("2027-01-14T08:00:00", berlin))
    }

    /** Task 8 review m3, m4: why `event` found nothing, from the calendar's state (id → visible to sync_events). */
    @Test
    fun no_event_explains() {
        assertEquals(
            "No event 77 in calendar 4 begins at that time. Pass the occurrence's utcStart as begin.",
            CalendarQuery.noEvent("4", "77", mapOf("4" to (true to true))),
        )
        val hidden = "Calendar 4 is hidden or not synced on this device, so its events are not read."
        assertEquals(hidden, CalendarQuery.noEvent("4", "77", mapOf("4" to (false to true))))
        assertEquals(hidden, CalendarQuery.noEvent("4", "77", mapOf("4" to (true to false))))
        assertEquals("No calendar 4 on this device.", CalendarQuery.noEvent("4", "77", emptyMap()))
    }

    @Test
    fun notes_for_missing_and_hidden() {
        val calendars = mapOf(
            "1" to (true to true),
            "2" to (false to true),
            "3" to (true to false),
        )
        assertEquals(
            listOf(
                mapOf("kind" to "gone", "items" to listOf("9")),
                mapOf("kind" to "hidden", "items" to listOf("2", "3")),
            ),
            CalendarQuery.notes(listOf("1", "2", "9", "3"), calendars),
        )
        assertEquals(emptyList<Any>(), CalendarQuery.notes(listOf("1"), calendars))
        // The only calendar named is gone: the note alone.
        assertEquals(listOf(mapOf("kind" to "gone", "items" to listOf("4"))), CalendarQuery.notes(listOf("4"), calendars))
    }

    /** Task 7's concern, seen on the emulator: an `Attendees` row repeats the event's columns. */
    @Test
    fun joined_columns_dropped() {
        val event = mapOf("_id" to 900L, "event_id" to 7L, "title" to "Standup", "rrule" to "FREQ=WEEKLY", "account_name" to "a")
        val attendee = mapOf(
            "_id" to 3L, "event_id" to 7L, "attendeeEmail" to "alex@example.com", "attendeeName" to "Alex",
            "title" to "Standup", "rrule" to "FREQ=WEEKLY", "account_name" to "a", "newColumn" to 1L,
        )
        assertEquals(
            listOf(mapOf("_id" to 3L, "event_id" to 7L, "attendeeEmail" to "alex@example.com", "attendeeName" to "Alex", "newColumn" to 1L)),
            CalendarQuery.ownColumns(listOf(attendee), event),
        )
    }

    private fun row(begin: String, end: String, allDay: Boolean = false): Map<String, Any?> =
        mapOf("begin" to ms(begin), "end" to ms(end), "allDay" to if (allDay) 1L else 0L)

    @Test
    fun keeps_all_day_by_local_date() {
        val holiday = row("2027-01-08T00:00:00Z", "2027-01-09T00:00:00Z", allDay = true)
        for (zone in listOf(auckland, ZoneId.of("America/Los_Angeles"))) {
            assertTrue(zone.id, CalendarQuery.keep(holiday, CalendarQuery.window("2027-01-08", "2027-01-08", zone, now)))
            assertFalse(zone.id, CalendarQuery.keep(holiday, CalendarQuery.window("2027-01-09", "2027-01-09", zone, now)))
            assertFalse(zone.id, CalendarQuery.keep(holiday, CalendarQuery.window("2027-01-07", "2027-01-07", zone, now)))
        }
        // A three-day event meets a window on its last day.
        val three = row("2027-01-08T00:00:00Z", "2027-01-11T00:00:00Z", allDay = true)
        assertTrue(CalendarQuery.keep(three, CalendarQuery.window("2027-01-10", "2027-01-12", auckland, now)))
        assertFalse(CalendarQuery.keep(three, CalendarQuery.window("2027-01-11", "2027-01-12", auckland, now)))
        // Timed occurrences are kept when [begin, end) meets the requested instants.
        val w = CalendarQuery.window("2027-01-07T09:00Z", "2027-01-07T10:00Z", berlin, now)
        assertTrue(CalendarQuery.keep(row("2027-01-07T08:30:00Z", "2027-01-07T09:30:00Z"), w))
        assertFalse(CalendarQuery.keep(row("2027-01-07T08:00:00Z", "2027-01-07T09:00:00Z"), w))
        assertFalse(CalendarQuery.keep(row("2027-01-07T10:00:00Z", "2027-01-07T11:00:00Z"), w))
        assertTrue(CalendarQuery.keep(row("2027-01-07T09:00:00Z", "2027-01-07T09:00:00Z"), w))
    }

    /** Review Focus 4, H14: 300 events with 20 000-character descriptions stop below the cap. */
    @Test
    fun reply_stops_before_cap() {
        val description = "https://example.com/a/b/c ".repeat(800).take(20_000)
        val events = (1..300).map { i ->
            JsCalendarMapper.event(
                mapOf(
                    "_id" to i.toLong(), "event_id" to i.toLong(), "calendar_id" to 1L,
                    "begin" to ms("2027-01-07T08:00:00Z") + i * hour, "end" to ms("2027-01-07T09:00:00Z") + i * hour,
                    "eventTimezone" to "Europe/Berlin", "title" to "Event $i", "description" to description,
                ),
                emptyList(), emptyList(), emptyList(), emptyList(),
            )
        }
        // JSONObject's text writes `/` as `\/`: JsonOut's bytes plus one per slash (H14).
        val size = { e: Map<String, Any?> -> JsonOut.write(e).let { it.toByteArray(Charsets.UTF_8).size + it.count { c -> c == '/' } } }
        val base = """{"events":[],"truncated":false,"notes":[]}""".length
        val cap = 1_048_576
        val (kept, truncated) = CalendarQuery.fill(events, limit = 300, base = base, cap = cap, size = size)
        assertTrue(truncated)
        assertTrue(kept.size in 1 until 300)
        val used = base + kept.sumOf { size(it) + 1 }
        assertTrue("used $used", used <= cap - CalendarQuery.NOTES_ROOM)
        assertFalse(CalendarQuery.fits(used, size(events[kept.size]) + 1, cap))
        // Under the cap, `limit` alone cuts: limit + 1 entries read, `limit` kept.
        val (few, cut) = CalendarQuery.fill(events.take(3), limit = 2, base = base, cap = cap, size = size)
        assertEquals(2, few.size)
        assertTrue(cut)
        val (all, whole) = CalendarQuery.fill(events.take(2), limit = 2, base = base, cap = cap, size = size)
        assertEquals(2, all.size)
        assertFalse(whole)
        assertTrue(CalendarQuery.fits(0, cap - CalendarQuery.NOTES_ROOM, cap))
        assertFalse(CalendarQuery.fits(1, cap - CalendarQuery.NOTES_ROOM, cap))
    }
}
