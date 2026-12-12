package app.pidroid.device.calendar

import java.time.DateTimeException
import java.time.Duration
import java.time.Instant
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Base64

/**
 * The design's mapping tables: a Calendar provider row (`Instances` with projection `null`, its
 * `Attendees`, `Reminders` and `ExtendedProperties` rows; a `Calendars` row) to a JSCalendar
 * `Event` (RFC 8984, with JMAP's `id`, `baseEventId`, `calendarIds`, `utcStart`, `utcEnd`,
 * `mayInviteOthers`, `hideAttendees`) or a JMAP `Calendar`. Pure: rows in as maps, JSON-shaped
 * Kotlin values out (`Map`, `List`, `String`, `Long`, `Double`, `Boolean`, `null`; P18).
 *
 * Full pass-through (B27): a column the tables map becomes its property, every other column a
 * vendor property `pidroid.app:<column>` (B44). A column [exclude] names is never read (B40). A
 * `null` value is omitted. On an event, the calendar's own columns ([CALENDAR_COLUMNS]) are not
 * repeated (P11): the agent reads them once from `list`.
 */
object JsCalendarMapper {
    private const val VENDOR = "pidroid.app:"
    private val UTC_TEXT: DateTimeFormatter = DateTimeFormatter.ofPattern("uuuu-MM-dd'T'HH:mm:ss'Z'").withZone(ZoneOffset.UTC)

    /** `CalendarContract.CalendarColumns`, the account columns and `Calendars`' `name` and `calendar_location`. */
    val CALENDAR_COLUMNS: Set<String> = setOf(
        "allowedAttendeeTypes", "allowedAvailability", "allowedReminders", "calendar_access_level", "calendar_color",
        "calendar_color_index", "calendar_displayName", "calendar_timezone", "canModifyTimeZone", "canOrganizerRespond",
        "isPrimary", "maxReminders", "ownerAccount", "sync_events", "visible", "account_name", "account_type", "name",
        "calendar_location",
    )

    /** The recurrence columns and the vendor properties an occurrence carries them in (P16). */
    private val SERIES = listOf(
        "rrule" to "seriesRecurrenceRules",
        "exrule" to "seriesExcludedRecurrenceRules",
        "rdate" to "seriesRecurrenceDates",
        "exdate" to "seriesExcludedDates",
    )

    /**
     * One occurrence ([row], an `Instances` row) as a JSCalendar `Event`, with its [attendees],
     * [reminders] and [extended] properties (empty for `events` and `search`).
     *
     * An occurrence of a recurring series (a row with `rrule` or `rdate`, or an exception with
     * `original_id`) has P15's `id`, `baseEventId` and `recurrenceId`, `recurrenceIdTimeZone`
     * (`null` for an all-day or floating series), and its series' recurrence as
     * `pidroid.app:series*` properties, never `recurrenceRules` (P16, RFC 8984 §4.3.1). For an
     * exception, [series] is the series' `Events` row (the one `original_id` names), which
     * holds the recurrence (Task 3 Decision 4). Text the parser cannot read stays as
     * `pidroid.app:<column>` (P1).
     */
    fun event(
        row: Map<String, Any?>,
        attendees: List<Map<String, Any?>>,
        reminders: List<Map<String, Any?>>,
        extended: List<Map<String, Any?>>,
        exclude: List<String>,
        series: Map<String, Any?>? = null,
    ): Map<String, Any?> {
        val r = Row(row, exclude)
        val out = linkedMapOf<String, Any?>("@type" to "Event")
        // `Instances._id` is the occurrence row's own id; the event is `event_id`.
        val eventId = (r.take("event_id") ?: r.peek("_id"))?.let(::id) ?: throw IllegalArgumentException("event row has no id")
        r.take("_id")
        r.take("calendar_id")?.let { out["calendarIds"] = mapOf(id(it) to true) }

        val allDay = flag(r.take("allDay"))
        val zoneText = r.peek("eventTimezone") as? String
        val zone = zoneText?.let(::zoneOf)
        if (zone != null || allDay) r.take("eventTimezone")
        val begin = long(r.take("begin")) ?: throw IllegalArgumentException("event row has no begin")
        val end = long(r.take("end")) ?: begin
        // The series' own start and length; `begin` and `end` are this occurrence's.
        r.take("dtstart"); r.take("dtend"); r.take("duration")
        val beginAt = Instant.ofEpochMilli(begin)
        val endAt = Instant.ofEpochMilli(end)
        if (allDay) {
            val first = beginAt.atZone(ZoneOffset.UTC).toLocalDate()
            out["showWithoutTime"] = true
            out["start"] = first.atStartOfDay().format(RecurrenceText.LOCAL)
            out["duration"] = "P${maxOf(0, ChronoUnit.DAYS.between(first, endAt.atZone(ZoneOffset.UTC).toLocalDate()))}D"
        } else {
            val start = beginAt.atZone(zone ?: ZoneOffset.UTC)
            out["start"] = start.toLocalDateTime().format(RecurrenceText.LOCAL)
            zone?.let { out["timeZone"] = it.id }
            out["duration"] = duration(start, endAt)
        }
        out["utcStart"] = UTC_TEXT.format(beginAt)
        out["utcEnd"] = UTC_TEXT.format(endAt)

        r.take("title")?.let { out["title"] = it }
        r.take("description")?.let { out["description"] = it }
        val locations = linkedMapOf<String, Any?>()
        (r.take("eventLocation") as? String)?.takeIf { it.isNotBlank() }?.let { locations["1"] = mapOf("@type" to "Location", "name" to it) }
        val endZone = r.take("eventEndTimezone") as? String
        if (!allDay && endZone != null && endZone != zoneText) {
            locations["end"] = mapOf("@type" to "Location", "relativeTo" to "end", "timeZone" to endZone)
        }
        if (locations.isNotEmpty()) out["locations"] = locations

        // P15, P16: the occurrence of a series.
        val originalId = r.peek("original_id")?.let(::id)
        val src = if (originalId != null) series?.let { Row(it, exclude) } else r
        val recurring = originalId != null || r.peek("rrule") != null || r.peek("rdate") != null
        val baseId = originalId ?: eventId
        if (recurring) {
            val seriesAllDay = when {
                originalId == null -> allDay
                src != null -> flag(src.peek("allDay"))
                else -> flag(r.peek("originalAllDay"))
            }
            val seriesZone = if (seriesAllDay) null else ((src?.peek("eventTimezone") ?: zoneText) as? String)?.let(::zoneOf)
            val ruleZone = if (seriesAllDay) ZoneOffset.UTC else seriesZone
            val original = if (originalId != null) long(r.take("originalInstanceTime")) ?: begin else begin
            out["id"] = "$baseId:$original"
            out["baseEventId"] = baseId
            out["recurrenceId"] = Instant.ofEpochMilli(original).atZone(ruleZone ?: ZoneOffset.UTC).toLocalDateTime().format(RecurrenceText.LOCAL)
            out["recurrenceIdTimeZone"] = seriesZone?.id
            for ((column, property) in SERIES) {
                val text = src?.peek(column) as? String ?: continue
                val lines = text.split('\n').filter { it.isNotBlank() }
                val parsed: List<Any?>? = if (column.endsWith("rule")) {
                    lines.map { RecurrenceText.rule(it, ruleZone, seriesAllDay) }.takeIf { null !in it }
                } else {
                    lines.map { RecurrenceText.dates(it, ruleZone) }.takeIf { null !in it }
                        ?.flatMap { dates -> dates!!.map { it.format(RecurrenceText.LOCAL) } }
                }
                if (parsed != null && parsed.isNotEmpty()) {
                    out[VENDOR + property] = parsed
                    if (src === r) r.take(column)
                } else if (src !== r) {
                    out[VENDOR + column] = text
                }
            }
        } else {
            out["id"] = eventId
        }
        val uid = (r.take("uid2445") as? String)?.takeIf { it.isNotBlank() }
        out["uid"] = uid ?: "pidroid-event-$baseId"

        when (long(r.peek("eventStatus"))) {
            0L -> "tentative"
            1L -> "confirmed"
            2L -> "cancelled"
            else -> null
        }?.let { out["status"] = it; r.take("eventStatus") }
        when (long(r.peek("availability"))) {
            0L -> { out["freeBusyStatus"] = "busy"; r.take("availability") }
            1L -> { out["freeBusyStatus"] = "free"; r.take("availability") }
            2L -> out["freeBusyStatus"] = "busy" // no tentative value: the raw value stays vendor
        }
        // The raw access level and color also stay vendor: neither maps exactly.
        when (long(r.peek("accessLevel"))) {
            1L -> "secret"
            2L -> "private"
            3L -> "public"
            else -> null
        }?.let { out["privacy"] = it }
        long(r.peek("displayColor"))?.let { out["color"] = color(it) }
        r.take("guestsCanInviteOthers")?.let { out["mayInviteOthers"] = flag(it) }
        r.take("guestsCanSeeGuests")?.let { out["hideAttendees"] = !flag(it) }

        val organizer = r.take("organizer") as? String
        organizer?.let { out["replyTo"] = mapOf("imip" to "mailto:$it") }
        val participants = linkedMapOf<String, Any?>()
        var organizerNamed = false
        attendees.forEachIndexed { i, a ->
            val p = Row(a, exclude)
            val key = (p.take("_id")?.let(::id) ?: "${i + 1}")
            p.take("event_id")
            if (organizer != null && (p.peek("attendeeEmail") as? String).equals(organizer, ignoreCase = true)) organizerNamed = true
            if (long(p.peek("attendeeRelationship")) == 2L) organizerNamed = true
            participants[key] = participant(p)
        }
        if (organizer != null && !organizerNamed) {
            participants["organizer"] = mapOf(
                "@type" to "Participant",
                "email" to organizer,
                "sendTo" to mapOf("imip" to "mailto:$organizer"),
                "kind" to "individual",
                "roles" to mapOf("owner" to true),
            )
        }
        if (participants.isNotEmpty()) out["participants"] = participants

        val alerts = linkedMapOf<String, Any?>()
        reminders.forEachIndexed { i, rem ->
            val a = Row(rem, exclude)
            val key = (a.take("_id")?.let(::id) ?: "${i + 1}")
            a.take("event_id")
            alerts[key] = alert(a)
        }
        if (alerts.isNotEmpty()) out["alerts"] = alerts

        val properties = linkedMapOf<String, Any?>()
        for (e in extended) {
            val x = Row(e, exclude)
            val name = x.peek("name") as? String ?: continue
            x.peek("value")?.let { properties[name] = plain(it) }
        }
        if (properties.isNotEmpty()) out[VENDOR + "extendedProperties"] = properties

        r.vendor(out, skip = CALENDAR_COLUMNS)
        return out
    }

    /** A `Calendars` row as a JMAP `Calendar` (draft-ietf-jmap-calendars §4, P31). */
    fun calendar(row: Map<String, Any?>, exclude: List<String>): Map<String, Any?> {
        val r = Row(row, exclude)
        val out = linkedMapOf<String, Any?>()
        r.take("_id")?.let { out["id"] = id(it) }
        out["name"] = r.take("calendar_displayName") ?: r.peek("name") ?: ""
        long(r.take("calendar_color"))?.let { out["color"] = color(it) }
        r.take("visible")?.let { out["isVisible"] = flag(it) }
        r.take("sync_events")?.let { out["isSubscribed"] = flag(it) }
        r.take("isPrimary")?.let { out["isDefault"] = flag(it) }
        r.take("calendar_timezone")?.let { out["timeZone"] = it }
        long(r.take("calendar_access_level"))?.let { out["myRights"] = rights(it) }
        r.take("account_name")?.let { out[VENDOR + "accountName"] = it }
        r.vendor(out, skip = emptySet())
        return out
    }

    /**
     * `myRights` from Android's ordered access levels: free/busy (100), read (200), respond
     * (300), contributor (500) and editor (600) as the design says, override (400) as respond;
     * owner (700) and root (800) all eight.
     */
    private fun rights(level: Long): Map<String, Boolean> = mapOf(
        "mayReadFreeBusy" to (level >= 100),
        "mayReadItems" to (level >= 200),
        "mayRSVP" to (level >= 300),
        "mayWriteOwn" to (level >= 500),
        "mayWriteAll" to (level >= 500),
        "mayUpdatePrivate" to (level >= 500),
        "mayShare" to (level >= 700),
        "mayDelete" to (level >= 700),
    )

    private fun participant(p: Row): Map<String, Any?> {
        val out = linkedMapOf<String, Any?>("@type" to "Participant")
        p.take("attendeeName")?.let { out["name"] = it }
        (p.take("attendeeEmail") as? String)?.let {
            out["email"] = it
            out["sendTo"] = mapOf("imip" to "mailto:$it")
        }
        val roles = linkedMapOf<String, Boolean>()
        val type = long(p.peek("attendeeType"))
        when (type) {
            0L, 1L, 3L -> { roles["attendee"] = true; p.take("attendeeType") }
            2L -> { roles["optional"] = true; p.take("attendeeType") }
        }
        out["kind"] = if (type == 3L) "resource" else "individual"
        // Performer (3) and speaker (4) have no role: the raw value stays vendor.
        when (long(p.peek("attendeeRelationship"))) {
            0L, 1L -> p.take("attendeeRelationship")
            2L -> { roles["owner"] = true; p.take("attendeeRelationship") }
        }
        // RFC 8984 §4.4.6: at least one role.
        if (roles.isEmpty()) roles["attendee"] = true
        out["roles"] = roles
        // None (0) is omitted; an unknown value stays vendor.
        val status = long(p.peek("attendeeStatus"))
        if (status in 0L..4L) p.take("attendeeStatus")
        when (status) {
            1L -> "accepted"
            2L -> "declined"
            3L -> "needs-action"
            4L -> "tentative"
            else -> null
        }?.let { out["participationStatus"] = it }
        p.vendor(out, emptySet())
        return out
    }

    private fun alert(a: Row): Map<String, Any?> {
        val out = linkedMapOf<String, Any?>("@type" to "Alert")
        // Email (2) maps; alert (1), alarm (4) and default (0) display. SMS (3) has no action:
        // display, with the raw method vendor.
        val method = long(a.peek("method"))
        out["action"] = if (method == 2L) "email" else "display"
        if (method in setOf(0L, 1L, 2L, 4L)) a.take("method")
        // MINUTES = -1 is the provider's default reminder: no offset, the raw value vendor.
        val minutes = long(a.peek("minutes"))
        out["trigger"] = when {
            minutes == null || minutes == -1L -> mapOf("@type" to "pidroid.app:DefaultTrigger")
            else -> {
                a.take("minutes")
                val offset = if (minutes >= 0) "-PT${minutes}M" else "PT${-minutes}M"
                mapOf("@type" to "OffsetTrigger", "offset" to offset, "relativeTo" to "start")
            }
        }
        a.vendor(out, emptySet())
        return out
    }

    /**
     * RFC 8984 §1.4.6 `Duration` from [start] to [end]: whole nominal days in the event's zone,
     * then the exact remainder (RFC 5545 §3.3.6), so a day across a DST change is `P1D` and an
     * hour is `PT1H` in any week.
     */
    private fun duration(start: ZonedDateTime, end: Instant): String {
        if (!end.isAfter(start.toInstant())) return "PT0S"
        var days = ChronoUnit.DAYS.between(start.toLocalDate(), end.atZone(start.zone).toLocalDate())
        while (days > 0 && start.plusDays(days).toInstant().isAfter(end)) days--
        val rest = Duration.between(start.plusDays(days).toInstant(), end).seconds
        val text = StringBuilder("P")
        if (days > 0) text.append(days).append('D')
        if (rest > 0 || days == 0L) {
            text.append('T')
            val h = rest / 3600
            val m = rest % 3600 / 60
            val s = rest % 60
            if (h > 0) text.append(h).append('H')
            if (m > 0) text.append(m).append('M')
            if (s > 0 || rest == 0L) text.append(s).append('S')
        }
        return text.toString()
    }

    /** `#rrggbb`: Android's ARGB int with the alpha dropped. */
    private fun color(argb: Long): String = "#%06x".format(argb and 0xFFFFFF)

    private fun id(v: Any): String = if (v is Number) v.toLong().toString() else v.toString()

    private fun flag(v: Any?): Boolean = when (v) {
        is Boolean -> v
        else -> (long(v) ?: 0L) != 0L
    }

    private fun long(v: Any?): Long? = when (v) {
        is Long -> v
        is Int, is Short, is Byte -> (v as Number).toLong()
        is String -> v.trim().toLongOrNull()
        else -> null
    }

    private fun zoneOf(id: String): ZoneId? = try {
        ZoneId.of(id)
    } catch (_: DateTimeException) {
        null
    }

    /** A cursor value as a JSON value: integers as `Long`, a blob as base64 text. */
    private fun plain(v: Any): Any = when (v) {
        is Int, is Short, is Byte -> (v as Number).toLong()
        is Float -> v.toDouble()
        is ByteArray -> Base64.getEncoder().encodeToString(v)
        is String, is Long, is Double, is Boolean -> v
        else -> v.toString()
    }

    private fun excluded(column: String, exclude: List<String>): Boolean = exclude.any {
        if (it.endsWith("*")) column.startsWith(it.dropLast(1)) else column == it
    }

    /** One row's non-null, not excluded columns, and which of them a property consumed. */
    private class Row(row: Map<String, Any?>, exclude: List<String>) {
        val values: Map<String, Any> = buildMap { for ((k, v) in row) if (v != null && !excluded(k, exclude)) put(k, v) }
        private val used = HashSet<String>()

        /** A column a property consumes: it is not repeated as a vendor property. */
        fun take(column: String): Any? = values[column].also { used += column }

        /** A column read but kept as a vendor property too (unless [take]n). */
        fun peek(column: String): Any? = values[column]

        /** Every column not consumed, as `pidroid.app:<column>`, unless [out] already has it. */
        fun vendor(out: MutableMap<String, Any?>, skip: Set<String>) {
            for ((k, v) in values) if (k !in used && k !in skip) out.putIfAbsent(VENDOR + k, plain(v))
        }
    }
}
