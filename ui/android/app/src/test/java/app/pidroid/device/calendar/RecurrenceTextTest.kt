package app.pidroid.device.calendar

import java.time.LocalDateTime
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** RFC 5545 §3.8.5.3 and RFC 7529 examples, read into JSCalendar `RecurrenceRule`s (RFC 8984 §4.3.3). */
class RecurrenceTextTest {
    private val berlin = ZoneId.of("Europe/Berlin")
    private val newYork = ZoneId.of("America/New_York")
    private val utc = ZoneId.of("UTC")

    private fun rule(text: String, zone: ZoneId? = berlin, allDay: Boolean = false) = RecurrenceText.rule(text, zone, allDay)

    private fun expected(vararg pairs: Pair<String, Any?>): Map<String, Any?> = mapOf("@type" to "RecurrenceRule", *pairs)

    private fun nDay(day: String, nth: Long? = null): Map<String, Any?> =
        if (nth == null) mapOf("@type" to "NDay", "day" to day) else mapOf("@type" to "NDay", "day" to day, "nthOfPeriod" to nth)

    @Test
    fun daily_count() {
        assertEquals(expected("frequency" to "daily", "count" to 10L), rule("FREQ=DAILY;COUNT=10"))
    }

    @Test
    fun utc_until_is_local_in_the_series_zone() {
        assertEquals(
            expected("frequency" to "daily", "until" to "1997-12-23T19:00:00"),
            rule("FREQ=DAILY;UNTIL=19971224T000000Z", newYork),
        )
    }

    @Test
    fun weekly_interval_wkst_byday() {
        assertEquals(
            expected("frequency" to "weekly", "interval" to 2L, "firstDayOfWeek" to "su", "byDay" to listOf(nDay("tu"), nDay("th"))),
            rule("FREQ=WEEKLY;INTERVAL=2;WKST=SU;BYDAY=TU,TH"),
        )
    }

    @Test
    fun last_friday_has_nth_of_period() {
        assertEquals(expected("frequency" to "monthly", "byDay" to listOf(nDay("fr", -1L))), rule("FREQ=MONTHLY;BYDAY=-1FR"))
        assertEquals(expected("frequency" to "monthly", "byDay" to listOf(nDay("mo", 2L))), rule("FREQ=MONTHLY;BYDAY=+2MO"))
    }

    @Test
    fun negative_month_day() {
        assertEquals(expected("frequency" to "monthly", "byMonthDay" to listOf(-3L)), rule("FREQ=MONTHLY;BYMONTHDAY=-3"))
    }

    @Test
    fun week_number() {
        assertEquals(
            expected("frequency" to "yearly", "byWeekNo" to listOf(20L), "byDay" to listOf(nDay("mo"))),
            rule("FREQ=YEARLY;BYWEEKNO=20;BYDAY=MO"),
        )
    }

    @Test
    fun last_work_day_of_the_month() {
        assertEquals(
            expected(
                "frequency" to "monthly",
                "byDay" to listOf("mo", "tu", "we", "th", "fr").map { nDay(it) },
                "bySetPosition" to listOf(-1L),
            ),
            rule("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1"),
        )
    }

    @Test
    fun rscale_and_skip() {
        assertEquals(
            expected("frequency" to "yearly", "rscale" to "gregorian", "byMonth" to listOf("2"), "byMonthDay" to listOf(29L), "skip" to "forward"),
            rule("FREQ=YEARLY;RSCALE=GREGORIAN;BYMONTH=2;BYMONTHDAY=29;SKIP=FORWARD"),
        )
        assertEquals(
            expected("frequency" to "yearly", "rscale" to "chinese", "byMonth" to listOf("5L")),
            rule("FREQ=YEARLY;RSCALE=CHINESE;BYMONTH=5L"),
        )
    }

    @Test
    fun times_of_day_and_year_days() {
        assertEquals(
            expected(
                "frequency" to "daily",
                "byHour" to listOf(9L, 17L),
                "byMinute" to listOf(0L, 30L),
                "bySecond" to listOf(0L),
            ),
            rule("FREQ=DAILY;BYHOUR=9,17;BYMINUTE=0,30;BYSECOND=0"),
        )
        assertEquals(expected("frequency" to "yearly", "byYearDay" to listOf(1L, 100L, -1L)), rule("FREQ=YEARLY;BYYEARDAY=1,100,-1"))
    }

    @Test
    fun date_only_until_depends_on_all_day() {
        assertEquals(
            expected("frequency" to "daily", "until" to "2027-12-31T00:00:00"),
            rule("FREQ=DAILY;UNTIL=20271231", utc, allDay = true),
        )
        assertEquals(
            expected("frequency" to "daily", "until" to "2027-12-31T23:59:59"),
            rule("FREQ=DAILY;UNTIL=20271231", berlin, allDay = false),
        )
    }

    @Test
    fun utc_until_on_an_all_day_series() {
        assertEquals(
            expected("frequency" to "daily", "until" to "2027-12-31T23:00:00"),
            rule("FREQ=DAILY;UNTIL=20271231T230000Z", utc, allDay = true),
        )
    }

    @Test
    fun anything_else_is_null() {
        for (text in listOf(
            "FREQ=SECONDLY;X-FOO=1",
            "FREQ=WEEKLY;FREQ=DAILY",
            "COUNT=x",
            "FREQ=DAILY;COUNT=x",
            "FREQ=FORTNIGHTLY;BYDAY=MO",
            "FREQ=DAILY;COUNT=2;UNTIL=20271231",
            "FREQ=DAILY;INTERVAL=0",
            "FREQ=MONTHLY;BYMONTHDAY=0",
            "FREQ=MONTHLY;BYMONTHDAY=32",
            "FREQ=WEEKLY;BYDAY=XX",
            "FREQ=WEEKLY;BYDAY=",
            "FREQ=YEARLY;BYMONTH=13",
            "FREQ=DAILY;UNTIL=20271331",
            "FREQ=DAILY;BOGUS",
            "",
        )) {
            assertNull(text, rule(text))
        }
    }

    @Test
    fun dates_with_a_zone() {
        assertEquals(
            listOf(LocalDateTime.of(2027, 1, 14, 9, 0), LocalDateTime.of(2027, 1, 21, 9, 0)),
            RecurrenceText.dates("TZID=Europe/Berlin;20270114T090000,20270121T090000", berlin),
        )
        // The provider's own form: a bare zone id before the values; converted to the series zone.
        assertEquals(
            listOf(LocalDateTime.of(2027, 1, 14, 3, 0)),
            RecurrenceText.dates("Europe/Berlin;20270114T090000", newYork),
        )
    }

    @Test
    fun utc_dates_convert_to_the_zone() {
        assertEquals(listOf(LocalDateTime.of(2027, 1, 14, 9, 0)), RecurrenceText.dates("20270114T080000Z", berlin))
        assertEquals(listOf(LocalDateTime.of(2027, 1, 14, 8, 0)), RecurrenceText.dates("20270114T080000Z", null))
    }

    @Test
    fun date_values_and_local_values() {
        assertEquals(
            listOf(LocalDateTime.of(2027, 1, 8, 0, 0), LocalDateTime.of(2027, 1, 9, 11, 15)),
            RecurrenceText.dates("20270108,20270109T101500", berlin),
        )
    }

    /** AOSP `RecurrenceSet.parseRecurrenceDates` reads a value with no zone prefix as UTC (Task 7 review M1). */
    @Test
    fun unprefixed_date_times_are_utc() {
        assertEquals(listOf(LocalDateTime.of(2027, 1, 14, 9, 0)), RecurrenceText.dates("20270114T080000", berlin))
        assertEquals(listOf(LocalDateTime.of(2027, 1, 14, 3, 0)), RecurrenceText.dates("20270114T080000", newYork))
        assertEquals(listOf(LocalDateTime.of(2027, 1, 14, 8, 0)), RecurrenceText.dates("20270114T080000", null))
        // The same instant written with `Z` reads the same.
        assertEquals(RecurrenceText.dates("20270114T080000Z", berlin), RecurrenceText.dates("20270114T080000", berlin))
    }

    @Test
    fun periods_and_garbage_are_null() {
        assertNull(RecurrenceText.dates("20270114T090000Z/PT1H", berlin))
        assertNull(RecurrenceText.dates("Mars/Olympus;20270114T090000", berlin))
        assertNull(RecurrenceText.dates("", berlin))
        assertNull(RecurrenceText.dates("2027-01-14", berlin))
    }
}
