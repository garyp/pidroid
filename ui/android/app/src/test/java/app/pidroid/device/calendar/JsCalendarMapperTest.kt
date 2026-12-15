package app.pidroid.device.calendar

import java.io.File
import java.time.Instant
import java.util.TimeZone
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The design's mapping tables (Android `CalendarContract` → JSCalendar Event, `Calendars` → JMAP
 * `Calendar`), checked against Task 3's golden `mapped.json` (P18, H17) and the review focus cases.
 */
class JsCalendarMapperTest {
    /** The declaration's `excludeColumns` (`core/schema/device-sources.json`). */
    private val exclude = listOf(
        "cal_sync*", "sync_data*", "_sync_id", "dirty", "mutators", "deleted", "lastSynced", "original_sync_id", "canPartiallyUpdate",
    )

    private val golden = File("../../../core/schema/tests/device/calendar/fixtures/mapped.json")

    private fun ms(utc: String): Long = Instant.parse("${utc}:00Z").toEpochMilli()

    /**
     * An `Instances` row as the provider returns it with projection `null`: the event's own
     * columns, the occurrence's, the calendar's (P11: not repeated on the event), sync columns
     * the declaration excludes, and nulls.
     */
    private fun instance(
        eventId: Long,
        calendarId: Long,
        begin: String,
        end: String,
        zone: String,
        title: String,
        uid: String?,
        color: Long,
        days: Pair<Long, Long>,
        minutes: Pair<Long, Long>,
        vararg extra: Pair<String, Any?>,
    ): Map<String, Any?> = linkedMapOf<String, Any?>(
        "_id" to eventId + 9000,
        "event_id" to eventId,
        "calendar_id" to calendarId,
        "begin" to ms(begin),
        "end" to ms(end),
        "startDay" to days.first,
        "endDay" to days.second,
        "startMinute" to minutes.first,
        "endMinute" to minutes.second,
        "dtstart" to ms(begin),
        "dtend" to ms(end),
        "duration" to null,
        "eventTimezone" to zone,
        "eventEndTimezone" to null,
        "allDay" to 0L,
        "title" to title,
        "description" to null,
        "eventLocation" to null,
        "uid2445" to uid,
        "eventStatus" to 1L,
        "availability" to 0L,
        "accessLevel" to 0L,
        "displayColor" to color,
        "organizer" to null,
        "guestsCanInviteOthers" to 1L,
        "guestsCanSeeGuests" to 1L,
        "guestsCanModify" to 0L,
        "hasAlarm" to 0L,
        "hasAttendeeData" to 0L,
        "isOrganizer" to 1L,
        "selfAttendeeStatus" to 0L,
        "rrule" to null,
        "rdate" to null,
        "exrule" to null,
        "exdate" to null,
        "original_id" to null,
        "originalInstanceTime" to null,
        // The calendar's columns, as the Instances view joins them (P11).
        "calendar_displayName" to "Work",
        "calendar_color" to color,
        "calendar_access_level" to 700L,
        "calendar_timezone" to "Europe/Berlin",
        "visible" to 1L,
        "sync_events" to 1L,
        "ownerAccount" to "work@example.com",
        "account_name" to "work@example.com",
        "account_type" to "com.example.sync",
        "maxReminders" to 5L,
        "canOrganizerRespond" to 1L,
        "isPrimary" to 1L,
        // Sync state the declaration excludes (B40).
        "_sync_id" to "remote-$eventId",
        "sync_data2" to "etag-7",
        "cal_sync1" to "work@example.com",
        "dirty" to 0L,
        "deleted" to 0L,
        "mutators" to null,
        "lastSynced" to 0L,
        "original_sync_id" to null,
    ).apply { putAll(extra) }

    private val work = -14776091L // #1e88e5
    private val personal = -12345273L // #43a047

    /** The Standup series' `Events` row (ORIGINAL_ID of the moved exception; Task 3 Decision 4). */
    private val standupSeries: Map<String, Any?> = mapOf(
        "_id" to 103L,
        "calendar_id" to 2L,
        "dtstart" to ms("2027-01-07T08:30"),
        "duration" to "P900S",
        "eventTimezone" to "Europe/Berlin",
        "allDay" to 0L,
        "rrule" to "FREQ=WEEKLY;BYDAY=TH;COUNT=4",
        "exdate" to "20270128T083000Z",
        "sync_data1" to "series-etag",
    )

    /** Each Task 3 fixture's input rows, through the mapper. */
    private fun fixtures(): Map<String, Map<String, Any?>> {
        val m = JsCalendarMapper
        val none = emptyList<Map<String, Any?>>()
        return linkedMapOf(
            "timed_berlin" to m.event(
                instance(
                    101, 2, "2027-01-07T08:00", "2027-01-07T09:00", "Europe/Berlin", "Planning", "planning-101@example.com", work,
                    2461413L to 2461413L, 540L to 600L,
                    "description" to "Quarterly planning.", "eventLocation" to "Room 4", "eventEndTimezone" to "Europe/Berlin",
                ),
                none, none, none, exclude,
            ),
            "all_day" to m.event(
                instance(
                    102, 5, "2027-01-08T00:00", "2027-01-09T00:00", "UTC", "Holiday", "holiday-102@example.com", personal,
                    2461414L to 2461415L, 0L to 0L,
                    "allDay" to 1L, "availability" to 1L,
                ),
                none, none, none, exclude,
            ),
            "weekly_occurrence" to m.event(
                instance(
                    103, 2, "2027-01-14T08:30", "2027-01-14T08:45", "Europe/Berlin", "Standup", "standup-103@example.com", work,
                    2461420L to 2461420L, 570L to 585L,
                    "dtstart" to ms("2027-01-07T08:30"), "dtend" to null, "duration" to "P900S",
                    "rrule" to "FREQ=WEEKLY;BYDAY=TH;COUNT=4", "exdate" to "20270128T083000Z", "lastDate" to 1801125900000L,
                ),
                none, none, none, exclude,
            ),
            "exception_occurrence" to m.event(
                instance(
                    113, 2, "2027-01-21T10:00", "2027-01-21T10:15", "Europe/Berlin", "Standup (moved)", "standup-103@example.com", work,
                    2461427L to 2461427L, 660L to 675L,
                    "original_id" to 103L, "originalInstanceTime" to ms("2027-01-21T08:30"), "originalAllDay" to 0L,
                ),
                none, none, none, exclude, series = standupSeries,
            ),
            "private_confidential" to m.event(
                instance(
                    105, 5, "2027-01-07T12:00", "2027-01-07T13:00", "Europe/Berlin", "Doctor", "doctor-105@example.com", personal,
                    2461413L to 2461413L, 780L to 840L,
                    "accessLevel" to 1L,
                ),
                none, none, none, exclude,
            ),
            "tentative_availability" to m.event(
                instance(
                    106, 2, "2027-01-07T14:00", "2027-01-07T14:30", "Europe/Berlin", "Maybe coffee", "maybe-106@example.com", work,
                    2461413L to 2461413L, 900L to 930L,
                    "eventStatus" to 0L, "availability" to 2L,
                ),
                none, none, none, exclude,
            ),
            "no_uid" to m.event(
                instance(
                    107, 5, "2027-01-07T16:00", "2027-01-07T17:00", "Europe/Berlin", "Local note", null, personal,
                    2461413L to 2461413L, 1020L to 1080L,
                ),
                none, none, none, exclude,
            ),
            "end_time_zone" to m.event(
                instance(
                    108, 2, "2027-01-09T23:00", "2027-01-10T07:00", "America/New_York", "Flight to London", "flight-108@example.com", work,
                    2461416L to 2461416L, 0L to 480L,
                    "eventLocation" to "JFK Terminal 4", "eventEndTimezone" to "Europe/London",
                ),
                none, none, none, exclude,
            ),
            "performer_attendee" to m.event(
                instance(
                    109, 5, "2027-01-12T18:00", "2027-01-12T20:00", "Europe/Berlin", "Concert", "concert-109@example.com", personal,
                    2461418L to 2461418L, 1140L to 1260L,
                    "hasAttendeeData" to 1L, "isOrganizer" to 0L, "organizer" to "organizer@example.com",
                ),
                listOf(
                    attendee(1, "Sam Singer", "singer@example.com", relationship = 3, type = 1, status = 1),
                    attendee(
                        2, "Stage", "stage@example.com", relationship = 1, type = 3, status = 3,
                        "attendeeIdentity" to "stage-7", "attendeeIdNamespace" to "rooms",
                    ),
                ),
                none, none, exclude,
            ),
            "sms_and_default_reminders" to m.event(
                instance(
                    110, 2, "2027-01-13T07:00", "2027-01-13T08:00", "Europe/Berlin", "Dentist", "dentist-110@example.com", work,
                    2461419L to 2461419L, 480L to 540L,
                    "hasAlarm" to 1L,
                ),
                none,
                listOf(reminder(1, 10, 1), reminder(2, 60, 2), reminder(3, 30, 3), reminder(4, -1, 0)),
                none, exclude,
            ),
            "unparseable_rule" to m.event(
                instance(
                    111, 5, "2027-01-11T09:00", "2027-01-11T10:00", "Europe/Berlin", "Odd rule", "odd-111@example.com", personal,
                    2461417L to 2461417L, 600L to 660L,
                    "dtend" to null, "duration" to "P3600S", "rrule" to "FREQ=FORTNIGHTLY;BYDAY=MO",
                ),
                none, none, none, exclude,
            ),
            "extended_properties" to m.event(
                instance(
                    112, 2, "2027-01-14T11:00", "2027-01-14T12:00", "Europe/Berlin", "Lunch", "lunch-112@example.com", work,
                    2461420L to 2461420L, 720L to 780L,
                    "customAppPackage" to "com.example.calendar", "customAppUri" to "content://com.example.calendar/112",
                    "eventColor_index" to "4",
                ),
                none, none,
                listOf(
                    mapOf("_id" to 1L, "event_id" to 112L, "name" to "vnd.example.meetingRoom", "value" to "R-12"),
                    mapOf("_id" to 2L, "event_id" to 112L, "name" to "vnd.example.flags", "value" to "3"),
                ),
                exclude,
            ),
            "calendar_owner" to m.calendar(
                calendarRow(2, "Work", work, visible = 1, primary = 1, level = 700, name = "work", "calendar_location" to "Berlin"),
                exclude,
            ),
            "calendar_freebusy" to m.calendar(
                calendarRow(7, "Team availability", -7461718L, visible = 0, primary = 0, level = 100, name = "team availability"),
                exclude,
            ),
        )
    }

    private fun attendee(
        id: Long,
        name: String,
        email: String,
        relationship: Long,
        type: Long,
        status: Long,
        vararg extra: Pair<String, Any?>,
    ): Map<String, Any?> = linkedMapOf<String, Any?>(
        "_id" to id,
        "event_id" to 109L,
        "attendeeName" to name,
        "attendeeEmail" to email,
        "attendeeRelationship" to relationship,
        "attendeeType" to type,
        "attendeeStatus" to status,
        "attendeeIdentity" to null,
        "attendeeIdNamespace" to null,
    ).apply { putAll(extra) }

    private fun reminder(id: Long, minutes: Long, method: Long): Map<String, Any?> =
        mapOf("_id" to id, "event_id" to 110L, "minutes" to minutes, "method" to method)

    private fun calendarRow(
        id: Long,
        displayName: String,
        color: Long,
        visible: Long,
        primary: Long,
        level: Long,
        name: String,
        vararg extra: Pair<String, Any?>,
    ): Map<String, Any?> = linkedMapOf<String, Any?>(
        "_id" to id,
        "calendar_displayName" to displayName,
        "calendar_color" to color,
        "visible" to visible,
        "sync_events" to 1L,
        "isPrimary" to primary,
        "calendar_timezone" to "Europe/Berlin",
        "calendar_access_level" to level,
        "account_name" to "work@example.com",
        "account_type" to "com.example.sync",
        "ownerAccount" to "work@example.com",
        "name" to name,
        "calendar_location" to null,
        "calendar_color_index" to null,
        "allowedReminders" to "0,1,2",
        "allowedAvailability" to "0,1,2",
        "allowedAttendeeTypes" to "0,1,2",
        "maxReminders" to 5L,
        "canOrganizerRespond" to 1L,
        "canModifyTimeZone" to 1L,
        "cal_sync1" to "token",
        "cal_sync10" to "x",
        "_sync_id" to "remote",
        "dirty" to 0L,
        "mutators" to null,
        "deleted" to 0L,
        "canPartiallyUpdate" to 0L,
    ).apply { putAll(extra) }

    @Test
    fun fixtures_match_golden() {
        val mapped = fixtures()
        val text = JsonOut.write(mapped)
        if (System.getenv("PIDROID_UPDATE_FIXTURES") == "1") {
            golden.writeText(text)
            return
        }
        val expected = golden.readText()
        // One fixture at a time first, so a failure names it.
        for ((name, value) in mapped) {
            val entry = "\"$name\":" + JsonOut.write(value)
            assertTrue("$name differs from mapped.json:\n$entry", expected.contains(entry))
        }
        assertEquals(expected, text)
    }

    @Test
    fun exception_occurrence_fields() {
        val e = fixtures().getValue("exception_occurrence")
        assertEquals("103", e["baseEventId"])
        assertEquals("2027-01-21T09:30:00", e["recurrenceId"])
        assertEquals("Europe/Berlin", e["recurrenceIdTimeZone"])
        assertEquals("103:${ms("2027-01-21T08:30")}", e["id"])
        assertEquals("2027-01-21T11:00:00", e["start"])
        assertEquals("standup-103@example.com", e["uid"])
        // The series' rules and dates (Decision 4), never the RFC 8984 series properties.
        assertEquals(
            listOf(mapOf("@type" to "RecurrenceRule", "frequency" to "weekly", "byDay" to listOf(mapOf("@type" to "NDay", "day" to "th")), "count" to 4L)),
            e["pidroid.app:seriesRecurrenceRules"],
        )
        assertEquals(listOf("2027-01-28T09:30:00"), e["pidroid.app:seriesExcludedDates"])
        for (key in listOf("recurrenceRules", "excludedRecurrenceRules", "recurrenceOverrides", "pidroid.app:originalInstanceTime")) {
            assertFalse(key, e.containsKey(key))
        }
        // The series row's excluded column stays out too.
        assertFalse(JsonOut.write(e).contains("series-etag"))
    }

    @Test
    fun occurrence_has_no_recurrence_rules() {
        val f = fixtures()
        val weekly = f.getValue("weekly_occurrence")
        assertTrue(weekly.containsKey("pidroid.app:seriesRecurrenceRules"))
        assertEquals("103", weekly["baseEventId"])
        assertEquals("2027-01-14T09:30:00", weekly["recurrenceId"])
        assertEquals("Europe/Berlin", weekly["recurrenceIdTimeZone"])
        val series = listOf("recurrenceRules", "excludedRecurrenceRules", "recurrenceOverrides")
        for (key in series) assertFalse(key, weekly.containsKey(key))

        val single = f.getValue("timed_berlin")
        for (key in series + listOf("recurrenceId", "recurrenceIdTimeZone", "baseEventId", "pidroid.app:seriesRecurrenceRules")) {
            assertFalse(key, single.containsKey(key))
        }
        assertEquals("101", single["id"])

        val allDaySeries = JsCalendarMapper.event(
            instance(
                120, 5, "2027-01-08T00:00", "2027-01-09T00:00", "UTC", "Birthday", "bd-120@example.com", personal,
                2461414L to 2461415L, 0L to 0L,
                "allDay" to 1L, "rrule" to "FREQ=YEARLY;UNTIL=20301231",
            ),
            emptyList(), emptyList(), emptyList(), exclude,
        )
        assertTrue(allDaySeries.containsKey("recurrenceIdTimeZone"))
        assertNull(allDaySeries["recurrenceIdTimeZone"])
        assertEquals("2027-01-08T00:00:00", allDaySeries["recurrenceId"])
        assertEquals("120:${ms("2027-01-08T00:00")}", allDaySeries["id"])
        assertEquals(
            listOf(mapOf("@type" to "RecurrenceRule", "frequency" to "yearly", "until" to "2030-12-31T00:00:00")),
            allDaySeries["pidroid.app:seriesRecurrenceRules"],
        )
        for (key in series) assertFalse(key, allDaySeries.containsKey(key))
        // `null` is written: RFC 8984 §4.3.2 asks for the property on every occurrence.
        assertTrue(JsonOut.write(allDaySeries).contains("\"recurrenceIdTimeZone\":null"))
    }

    @Test
    fun dst_week_keeps_durations() {
        // Europe/Berlin moves to summer time on 2027-03-28: 09:00 is 08:00Z before, 07:00Z after.
        val before = event("2027-03-25T08:00", "2027-03-25T09:00", "Europe/Berlin")
        val after = event("2027-04-01T07:00", "2027-04-01T08:00", "Europe/Berlin")
        assertEquals("PT1H", before["duration"])
        assertEquals("PT1H", after["duration"])
        assertEquals("2027-03-25T09:00:00", before["start"])
        assertEquals("2027-04-01T09:00:00", after["start"])
        assertEquals("2027-03-25T08:00:00Z", before["utcStart"])
        assertEquals("2027-04-01T07:00:00Z", after["utcStart"])
        // Across the change: days are nominal, the time part exact (RFC 8984 §1.4.6, RFC 5545
        // §3.3.6). 22:00 CET to 08:00 CEST is nine hours.
        val overnight = event("2027-03-27T21:00", "2027-03-28T06:00", "Europe/Berlin")
        assertEquals("2027-03-27T22:00:00", overnight["start"])
        assertEquals("PT9H", overnight["duration"])
        // A day across the change is one nominal day: 09:00 to 09:00 local.
        assertEquals("P1D", event("2027-03-27T08:00", "2027-03-28T07:00", "Europe/Berlin")["duration"])
        // Days and a remainder.
        assertEquals("P1DT2H30M", event("2027-01-07T08:00", "2027-01-08T10:30", "Europe/Berlin")["duration"])
        assertEquals("PT0S", event("2027-01-07T08:00", "2027-01-07T08:00", "Europe/Berlin")["duration"])
    }

    private fun event(begin: String, end: String, zone: String, vararg extra: Pair<String, Any?>): Map<String, Any?> =
        JsCalendarMapper.event(
            instance(130, 2, begin, end, zone, "Meeting", "m-130@example.com", work, 1L to 1L, 0L to 0L, *extra),
            emptyList(), emptyList(), emptyList(), exclude,
        )

    /** Ruling 27: `utcStart` and `utcEnd` end in `Z`, whatever zone the event is in, and `begin` takes them back. */
    @Test
    fun utc_times_end_in_z() {
        for (zone in listOf("Europe/Berlin", "America/New_York", "Pacific/Auckland", "UTC")) {
            val e = event("2027-01-07T09:00", "2027-01-07T10:00", zone)
            assertEquals(zone, true, (e["utcStart"] as String).endsWith("Z"))
            assertEquals(zone, true, (e["utcEnd"] as String).endsWith("Z"))
            assertEquals(zone, "2027-01-07T09:00:00Z", (e["utcStart"] as String))
        }
    }

    @Test
    fun all_day_same_date_in_both_zones() {
        val saved = TimeZone.getDefault()
        try {
            val seen = listOf("Pacific/Auckland", "America/Los_Angeles").map { zone ->
                TimeZone.setDefault(TimeZone.getTimeZone(zone))
                event("2027-01-08T00:00", "2027-01-09T00:00", zone, "allDay" to 1L)
            }
            for (e in seen) {
                assertEquals(true, e["showWithoutTime"])
                assertEquals("2027-01-08T00:00:00", e["start"])
                assertEquals("P1D", e["duration"])
                assertFalse(e.containsKey("timeZone"))
            }
            assertEquals(JsonOut.write(seen[0]), JsonOut.write(seen[1]))
            val twoDays = event("2027-01-08T00:00", "2027-01-10T00:00", "UTC", "allDay" to 1L)
            assertEquals("P2D", twoDays["duration"])
        } finally {
            TimeZone.setDefault(saved)
        }
    }

    @Test
    fun excluded_never_emitted() {
        val f = fixtures()
        val withAttendees = JsCalendarMapper.event(
            instance(140, 2, "2027-01-07T08:00", "2027-01-07T09:00", "Europe/Berlin", "Sync", "s-140@example.com", work, 1L to 1L, 0L to 0L),
            listOf(attendee(1, "Alex", "alex@example.com", 1, 1, 1, "cal_sync1" to "a", "sync_data2" to "b", "dirty" to 1L)),
            listOf(reminder(1, 5, 1) + ("sync_data2" to "r")),
            emptyList(),
            exclude,
        )
        for (value in f.values + withAttendees) {
            val text = JsonOut.write(value)
            for (column in listOf("cal_sync", "sync_data", "_sync_id", "dirty", "mutators", "deleted", "lastSynced", "original_sync_id", "canPartiallyUpdate")) {
                assertFalse("$column in $text", text.contains(column))
            }
        }
        // An exclusion that names a mapped column wins too.
        val noTitle = JsCalendarMapper.event(
            instance(141, 2, "2027-01-07T08:00", "2027-01-07T09:00", "Europe/Berlin", "Hidden", null, work, 1L to 1L, 0L to 0L),
            emptyList(), emptyList(), emptyList(), exclude + "title",
        )
        assertFalse(noTitle.containsKey("title"))
        assertFalse(JsonOut.write(noTitle).contains("Hidden"))
    }

    @Test
    fun unknown_column_is_vendor() {
        val e = event(
            "2027-01-07T08:00", "2027-01-07T09:00", "Europe/Berlin",
            "x-extra" to "kept", "vendorCount" to 3, "eventColor" to -1L, "hasExtendedProperties" to 1L, "nothing" to null,
        )
        assertEquals("kept", e["pidroid.app:x-extra"])
        assertEquals(3L, e["pidroid.app:vendorCount"])
        assertEquals(-1L, e["pidroid.app:eventColor"])
        assertEquals(1L, e["pidroid.app:hasExtendedProperties"])
        assertFalse(e.containsKey("pidroid.app:nothing"))
        val c = JsCalendarMapper.calendar(calendarRow(9, "Other", work, 1, 0, 200, "other", "x-sync-hint" to "kept"), exclude)
        assertEquals("kept", c["pidroid.app:x-sync-hint"])
    }

    @Test
    fun calendar_columns_not_on_events() {
        for (column in listOf("calendar_displayName", "calendar_color", "calendar_access_level", "visible", "sync_events", "ownerAccount", "account_name", "account_type", "isPrimary", "maxReminders", "canOrganizerRespond", "calendar_timezone")) {
            assertTrue(column, column in JsCalendarMapper.CALENDAR_COLUMNS)
        }
        for ((name, value) in fixtures()) {
            if (value["@type"] != "Event") continue
            for (column in JsCalendarMapper.CALENDAR_COLUMNS) {
                assertFalse("$name has $column", value.containsKey("pidroid.app:$column"))
            }
            assertFalse(name, value.containsKey("pidroid.app:accountName"))
        }
    }

    @Test
    fun unparseable_rule_vendor_text() {
        val e = fixtures().getValue("unparseable_rule")
        assertEquals("FREQ=FORTNIGHTLY;BYDAY=MO", e["pidroid.app:rrule"])
        assertFalse(e.containsKey("recurrenceRules"))
        assertFalse(e.containsKey("pidroid.app:seriesRecurrenceRules"))
        assertEquals("111", e["baseEventId"])
        // An unreadable EXDATE also goes as text; the readable rule still maps.
        val odd = event(
            "2027-01-07T08:00", "2027-01-07T09:00", "Europe/Berlin",
            "rrule" to "FREQ=DAILY\nFREQ=WEEKLY;BYDAY=MO", "exdate" to "20270108T080000Z/PT1H",
        )
        assertEquals("20270108T080000Z/PT1H", odd["pidroid.app:exdate"])
        assertFalse(odd.containsKey("pidroid.app:seriesExcludedDates"))
        assertEquals(2, (odd["pidroid.app:seriesRecurrenceRules"] as List<*>).size)
        // One bad line keeps the whole column as text.
        val half = event("2027-01-07T08:00", "2027-01-07T09:00", "Europe/Berlin", "rrule" to "FREQ=DAILY\nFREQ=NEVER")
        assertEquals("FREQ=DAILY\nFREQ=NEVER", half["pidroid.app:rrule"])
        assertFalse(half.containsKey("pidroid.app:seriesRecurrenceRules"))
    }

    @Test
    fun json_out_escapes() {
        assertEquals("""{"a":[true,null,"x",1,-2.5],"b":{}}""", JsonOut.write(mapOf("b" to emptyMap<String, Any>(), "a" to listOf(true, null, "x", 1, -2.5))))
        assertEquals(
            "\"q\\\"b\\\\s/\\n\\r\\t\\b\\f\\u0000\\u001f\u007f\u2028\u2029😀\"",
            JsonOut.write("q\"b\\s/\n\r\t\b\u000c\u0000\u001f\u007f\u2028\u2029😀"),
        )
        // A lone surrogate is escaped, so the text stays valid UTF-8.
        assertEquals("\"\\ud800x\"", JsonOut.write("\ud800x"))
        // Keys sort by code point: "😀" (U+1F600) after "\uffff".
        assertEquals("{\"Z\":1,\"a\":2,\"\uffff\":3,\"😀\":4}", JsonOut.write(mapOf("😀" to 4, "a" to 2, "\uffff" to 3, "Z" to 1)))
        assertThrows(IllegalArgumentException::class.java) { JsonOut.write(Double.NaN) }
        assertThrows(IllegalArgumentException::class.java) { JsonOut.write(Any()) }
    }

    @Test
    fun calendar_rights_follow_access_level() {
        fun rights(level: Long) = JsCalendarMapper.calendar(calendarRow(3, "C", work, 1, 0, level, "c"), exclude)["myRights"] as Map<*, *>
        assertTrue(rights(0).values.none { it == true })
        assertEquals(8, rights(0).size)
        assertEquals(setOf("mayReadFreeBusy", "mayReadItems"), rights(200).filterValues { it == true }.keys)
        assertEquals(setOf("mayReadFreeBusy", "mayReadItems", "mayRSVP"), rights(300).filterValues { it == true }.keys)
        assertEquals(
            setOf("mayReadFreeBusy", "mayReadItems", "mayRSVP", "mayWriteOwn", "mayWriteAll", "mayUpdatePrivate"),
            rights(600).filterValues { it == true }.keys,
        )
        assertTrue(rights(800).values.all { it == true })
    }
}
