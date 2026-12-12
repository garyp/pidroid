package app.pidroid.device.calendar

import java.time.DateTimeException
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter

/**
 * Parses the recurrence text the Calendar provider stores (`RRULE`, `EXRULE`, `RDATE`,
 * `EXDATE`; RFC 5545 §3.3.10, §3.8.5) into JSCalendar fields (RFC 8984 §4.3). A parser, not an
 * expander: `Instances` already expands the series (plan P1). Anything it does not read exactly
 * is `null`, and the mapper keeps the text as a vendor property, never a guessed rule.
 */
object RecurrenceText {
    /** RFC 8984 `LocalDateTime`: always with seconds (`LocalDateTime.toString` drops `:00`). */
    val LOCAL: DateTimeFormatter = DateTimeFormatter.ofPattern("uuuu-MM-dd'T'HH:mm:ss")

    private val FREQUENCIES = setOf("SECONDLY", "MINUTELY", "HOURLY", "DAILY", "WEEKLY", "MONTHLY", "YEARLY")
    private val DAYS = setOf("MO", "TU", "WE", "TH", "FR", "SA", "SU")
    private val SKIPS = setOf("OMIT", "BACKWARD", "FORWARD")
    private val NUMBER = Regex("[+-]?[0-9]{1,9}")
    private val NDAY = Regex("([+-]?[0-9]{1,2})?(MO|TU|WE|TH|FR|SA|SU)")
    private val MONTH = Regex("0?([1-9]|1[0-2])(L?)")
    private val DATE = Regex("([0-9]{4})([0-9]{2})([0-9]{2})")
    private val DATE_TIME = Regex("([0-9]{4})([0-9]{2})([0-9]{2})T([0-9]{2})([0-9]{2})([0-9]{2})(Z?)")

    /**
     * One `RRULE` or `EXRULE` value as a JSCalendar `RecurrenceRule`, or `null` for anything
     * else (an `X-` or unknown part, a repeated part, a bad value, `COUNT` with `UNTIL`).
     * `UNTIL` (P17): a UTC value becomes local time in [zone] (UTC when `null`); a local value
     * is kept; a date-only value becomes `<date>T00:00:00` on an [allDay] series and
     * `<date>T23:59:59` on a timed one (invalid under RFC 5545, read leniently).
     */
    fun rule(text: String, zone: ZoneId?, allDay: Boolean): Map<String, Any?>? {
        val parts = LinkedHashMap<String, String>()
        for (part in text.trim().split(';')) {
            if (part.isEmpty()) continue
            val eq = part.indexOf('=')
            if (eq <= 0) return null
            val name = part.substring(0, eq).uppercase()
            if (parts.put(name, part.substring(eq + 1)) != null) return null
        }
        val out = linkedMapOf<String, Any?>("@type" to "RecurrenceRule")
        val freq = parts.remove("FREQ")?.uppercase()?.takeIf { it in FREQUENCIES } ?: return null
        out["frequency"] = freq.lowercase()
        for ((name, value) in parts) {
            val v = value.uppercase()
            when (name) {
                "INTERVAL" -> out["interval"] = int(v, 1, Int.MAX_VALUE) ?: return null
                "COUNT" -> out["count"] = int(v, 1, Int.MAX_VALUE) ?: return null
                "UNTIL" -> out["until"] = until(v, zone, allDay) ?: return null
                "RSCALE" -> out["rscale"] = value.lowercase().takeIf { it.isNotEmpty() } ?: return null
                "SKIP" -> out["skip"] = v.takeIf { it in SKIPS }?.lowercase() ?: return null
                "WKST" -> out["firstDayOfWeek"] = v.takeIf { it in DAYS }?.lowercase() ?: return null
                "BYDAY" -> out["byDay"] = list(v) { nDay(it) } ?: return null
                "BYMONTH" -> out["byMonth"] = list(v) { m -> MONTH.matchEntire(m)?.let { it.groupValues[1] + it.groupValues[2] } } ?: return null
                "BYMONTHDAY" -> out["byMonthDay"] = list(v) { signed(it, 31) } ?: return null
                "BYYEARDAY" -> out["byYearDay"] = list(v) { signed(it, 366) } ?: return null
                "BYWEEKNO" -> out["byWeekNo"] = list(v) { signed(it, 53) } ?: return null
                "BYSETPOS" -> out["bySetPosition"] = list(v) { signed(it, 366) } ?: return null
                "BYHOUR" -> out["byHour"] = list(v) { int(it, 0, 23) } ?: return null
                "BYMINUTE" -> out["byMinute"] = list(v) { int(it, 0, 59) } ?: return null
                "BYSECOND" -> out["bySecond"] = list(v) { int(it, 0, 60) } ?: return null
                else -> return null
            }
        }
        if ("count" in out && "until" in out) return null
        return out
    }

    /**
     * One `RDATE` or `EXDATE` value: an optional zone prefix (`TZID=<zone>;`, or the provider's
     * bare `<zone>;`), then comma-separated `DATE` or `DATE-TIME` values. A `DATE` is
     * `<date>T00:00:00`; a `DATE-TIME` is converted to [zone] (UTC when `null`) from its prefix
     * zone, or from UTC when it has none or ends in `Z`: AOSP `calendarcommon2`
     * `RecurrenceSet.parseRecurrenceDates` reads a value with no `<zone>;` prefix as UTC
     * (`Time.TIMEZONE_UTC`), so the dates are the ones Android expands. `null` for a `PERIOD`
     * or anything else.
     */
    fun dates(text: String, zone: ZoneId?): List<LocalDateTime>? {
        var values = text.trim()
        var from: ZoneId = ZoneOffset.UTC
        val semi = values.indexOf(';')
        if (semi >= 0) {
            val id = values.substring(0, semi).removePrefix("TZID=")
            from = zoneOf(id) ?: return null
            values = values.substring(semi + 1)
        }
        if (values.isEmpty()) return null
        val to = zone ?: ZoneOffset.UTC
        return values.split(',').map { v ->
            DATE.matchEntire(v)?.let { return@map localDate(it)?.atStartOfDay() ?: return null }
            val m = DATE_TIME.matchEntire(v) ?: return null
            val local = localDateTime(m) ?: return null
            when {
                m.groupValues[7] == "Z" -> local.atOffset(ZoneOffset.UTC).atZoneSameInstant(to).toLocalDateTime()
                from != to -> local.atZone(from).withZoneSameInstant(to).toLocalDateTime()
                else -> local
            }
        }
    }

    private fun until(v: String, zone: ZoneId?, allDay: Boolean): String? {
        DATE.matchEntire(v)?.let { m ->
            val date = localDate(m) ?: return null
            return (if (allDay) date.atStartOfDay() else date.atTime(23, 59, 59)).format(LOCAL)
        }
        val m = DATE_TIME.matchEntire(v) ?: return null
        val local = localDateTime(m) ?: return null
        if (m.groupValues[7] != "Z") return local.format(LOCAL)
        return local.atOffset(ZoneOffset.UTC).atZoneSameInstant(zone ?: ZoneOffset.UTC).toLocalDateTime().format(LOCAL)
    }

    private fun nDay(v: String): Map<String, Any?>? {
        val m = NDAY.matchEntire(v) ?: return null
        val out = linkedMapOf<String, Any?>("@type" to "NDay", "day" to m.groupValues[2].lowercase())
        if (m.groupValues[1].isNotEmpty()) out["nthOfPeriod"] = signed(m.groupValues[1], 53) ?: return null
        return out
    }

    /** A comma-separated list, each item read by [item]; `null` if any item is not. */
    private fun <T> list(v: String, item: (String) -> T?): List<T>? =
        v.split(',').map { item(it) ?: return null }

    private fun int(v: String, min: Int, max: Int): Long? =
        if (NUMBER.matches(v)) v.toLong().takeIf { it in min..max } else null

    /** A non-zero value in `-max..max`. */
    private fun signed(v: String, max: Int): Long? = int(v, -max, max)?.takeIf { it != 0L }

    private fun localDate(m: MatchResult): LocalDate? = try {
        LocalDate.of(m.groupValues[1].toInt(), m.groupValues[2].toInt(), m.groupValues[3].toInt())
    } catch (_: DateTimeException) {
        null
    }

    private fun localDateTime(m: MatchResult): LocalDateTime? = try {
        localDate(m)?.atTime(m.groupValues[4].toInt(), m.groupValues[5].toInt(), m.groupValues[6].toInt())
    } catch (_: DateTimeException) {
        null
    }

    private fun zoneOf(id: String): ZoneId? = try {
        ZoneId.of(id)
    } catch (_: DateTimeException) {
        null
    }
}
