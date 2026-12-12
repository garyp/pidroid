package app.pidroid.device.calendar

import java.time.DateTimeException
import java.time.Duration
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.temporal.ChronoUnit

/** How `search` finds events (P13): the provider's search URI, or `LIKE` on title and location. */
enum class SearchMode { PROVIDER, LIKE }

/**
 * `CalendarSource`'s pure parts, unit-tested on the JVM: the requested window and the wider one
 * the `Instances` query uses (P12, P34), the fixed selection with every value `?`-bound (H13),
 * the `LIKE` pattern (P13), which rows the window keeps, the `gone`/`hidden` notes, and the
 * reply-size stop (P19). Arguments are re-checked as Rust checked them; a bad one throws
 * [IllegalArgumentException], which `DeviceSources.call` answers as `{"error": text}`.
 */
object CalendarQuery {
    /** Rust's `range` rule for `events` and `search`. */
    const val MAX_DAYS = 366L
    /**
     * The most calendar ids Kotlin takes: a sanity bound, not a product limit (Task 8 review m1).
     * Rust passes the items the call runs on: the ones the agent named (at most 50, Rust's limit)
     * or, when it named none, every covered calendar, which has no fixed upper bound. Each id is
     * one `?`; SQLite since 3.32 allows 32 766 host parameters, and API 36 ships a newer SQLite.
     */
    const val MAX_IDS = 10_000
    /** The room kept for `notes` below the declared `replyBytes` (P19). */
    const val NOTES_ROOM = 16_384
    /** `search` with neither `from` nor `to`: now to now + 90 days (P12). */
    private const val SEARCH_DAYS = 90L
    /** The `Instances` query reaches this far past each end of the window (P34). */
    private val WIDEN: Duration = Duration.ofHours(14)

    /**
     * A call's time window. [startMs]..[endMs] (end exclusive) are the requested instants that
     * timed occurrences must meet; [firstDay]..[lastDay] (inclusive) the requested local dates
     * that an all-day event's dates must meet; [queryBeginMs]..[queryEndMs] the wider range the
     * `Instances` URI is given, so an all-day event in any zone is found (P34).
     */
    data class Window(
        val startMs: Long,
        val endMs: Long,
        val firstDay: LocalDate,
        val lastDay: LocalDate,
        val queryBeginMs: Long,
        val queryEndMs: Long,
    )

    /** A `when` argument (Rust's `kinds::parse_when` forms). */
    private sealed interface When {
        data class Date(val date: LocalDate) : When
        data class Local(val time: LocalDateTime) : When
        data class At(val instant: Instant) : When
    }

    private fun parseWhen(text: String): When = try {
        when {
            text.length == 10 -> When.Date(LocalDate.parse(text))
            text.endsWith("Z") || text.length > 16 && text.substring(16).let { '+' in it || '-' in it } ->
                When.At(OffsetDateTime.parse(text).toInstant())
            else -> When.Local(LocalDateTime.parse(text))
        }
    } catch (e: DateTimeException) {
        throw IllegalArgumentException("not a date or a date-time: ${text.take(64)}")
    }

    /** The instant [w] starts at in [zone] (a date: the start of that day). */
    private fun startOf(w: When, zone: ZoneId): Instant = when (w) {
        is When.Date -> w.date.atStartOfDay(zone).toInstant()
        is When.Local -> w.time.atZone(zone).toInstant()
        is When.At -> w.instant
    }

    /** The instant [w] ends at in [zone]: a date is inclusive (the start of the next day). */
    private fun endOf(w: When, zone: ZoneId): Instant =
        if (w is When.Date) w.date.plusDays(1).atStartOfDay(zone).toInstant() else startOf(w, zone)

    /** The instant `event`'s `begin` names: a date is the start of that day in [zone]. */
    fun instant(text: String, zone: ZoneId): Instant = startOf(parseWhen(text), zone)

    /**
     * The window of [from]..[to] in [zone] (P12): both or neither; neither is [now] to now + 90
     * days (`search`). Re-checks Rust's `range` rule as Rust counts it: one form for both, `to`
     * after `from` (a date `to` may equal `from`), at most [MAX_DAYS] (dates inclusive).
     */
    fun window(from: String?, to: String?, zone: ZoneId, now: Instant): Window {
        val (start, end) = when {
            from == null && to == null -> now to now.plus(Duration.ofDays(SEARCH_DAYS))
            from == null || to == null -> throw IllegalArgumentException("from and to go together: give both or neither")
            else -> {
                val f = parseWhen(from)
                val t = parseWhen(to)
                checkRange(f, t)
                startOf(f, zone) to endOf(t, zone)
            }
        }
        require(end.isAfter(start)) { "to must be after from" }
        return Window(
            startMs = start.toEpochMilli(),
            endMs = end.toEpochMilli(),
            firstDay = start.atZone(zone).toLocalDate(),
            lastDay = end.minusMillis(1).atZone(zone).toLocalDate(),
            queryBeginMs = start.minus(WIDEN).toEpochMilli(),
            queryEndMs = end.plus(WIDEN).toEpochMilli(),
        )
    }

    /** Rust's `kinds::check_range`. */
    private fun checkRange(f: When, t: When) {
        val span = when {
            f is When.Date && t is When.Date -> {
                require(!t.date.isBefore(f.date)) { "to is before from" }
                require(ChronoUnit.DAYS.between(f.date, t.date) + 1 <= MAX_DAYS) { "the range is longer than $MAX_DAYS days" }
                return
            }
            f is When.Local && t is When.Local -> Duration.between(f.time, t.time)
            f is When.At && t is When.At -> Duration.between(f.instant, t.instant)
            else -> throw IllegalArgumentException("from and to must have the same form")
        }
        require(span > Duration.ZERO) { "to must be after from" }
        require(span <= Duration.ofDays(MAX_DAYS)) { "the range is longer than $MAX_DAYS days" }
    }

    /** [ids] re-checked: 1 to [MAX_IDS] decimal ids. */
    fun checkIds(ids: List<String>): List<String> {
        require(ids.size in 1..MAX_IDS) { "calendars must list 1 to $MAX_IDS ids" }
        require(ids.all(::decimal)) { "calendars must hold decimal ids" }
        return ids
    }

    /** A decimal id, as Rust's `id` kind writes one. */
    fun decimal(id: String): Boolean = id.isNotEmpty() && id.length <= 19 && id.all { it in '0'..'9' }

    /**
     * The `Instances` selection over the calendars [ids] (H13: visible and synced ones only),
     * with `LIKE` on title and location when [likeQuery] is given (P13). Only `?` placeholders
     * carry values.
     */
    fun selection(ids: List<String>, likeQuery: String? = null): Pair<String, Array<String>> {
        checkIds(ids)
        val sql = StringBuilder("calendar_id IN (")
            .append(ids.joinToString(",") { "?" })
            .append(") AND visible = 1 AND sync_events = 1")
        val args = ids.toMutableList()
        if (likeQuery != null) {
            sql.append(" AND (title LIKE ? ESCAPE '\\' OR eventLocation LIKE ? ESCAPE '\\')")
            val pattern = likePattern(likeQuery)
            args += pattern
            args += pattern
        }
        return sql.toString() to args.toTypedArray()
    }

    /**
     * The `event` op's selection (P15): the occurrence of series or exception [eventId] in
     * [calendarId], in a visible, synced calendar only, as `events` and `search` read (H13, Task 8
     * review m3). Only `?` placeholders carry values.
     */
    fun eventSelection(calendarId: String, eventId: String): Pair<String, Array<String>> {
        require(decimal(calendarId) && decimal(eventId)) { "calendarId and eventId must be decimal ids" }
        return "(event_id = ? OR original_id = ?) AND calendar_id = ? AND visible = 1 AND sync_events = 1" to
            arrayOf(eventId, eventId, calendarId)
    }

    /**
     * Why `event` found no occurrence, from [calendars] (id → visible to sync_events, the
     * calendar's row if it exists): the calendar is gone, or hidden or not synced (the same
     * `gone`/`hidden` cases as [notes]), else no occurrence begins at `begin`, with the hint a
     * model needs to retry (Task 8 review m4). `event`'s result has no `notes`, so these are its
     * error text.
     */
    fun noEvent(calendarId: String, eventId: String, calendars: Map<String, Pair<Boolean, Boolean>>): String =
        when (notes(listOf(calendarId), calendars).firstOrNull()?.get("kind")) {
            "gone" -> "No calendar $calendarId on this device."
            "hidden" -> "Calendar $calendarId is hidden or not synced on this device, so its events are not read."
            else -> "No event $eventId in calendar $calendarId begins at that time. Pass the occurrence's utcStart as begin."
        }

    /** `%<q>%` with `\`, `%` and `_` escaped by `\` (`ESCAPE '\'`). */
    fun likePattern(q: String): String {
        val out = StringBuilder("%")
        for (c in q) {
            if (c == '\\' || c == '%' || c == '_') out.append('\\')
            out.append(c)
        }
        return out.append('%').toString()
    }

    /**
     * Whether [window] keeps the occurrence [row] (`begin`, `end`, `allDay`, P34): a timed one
     * when `[begin, end)` meets the requested instants (a zero-length one when it lies in
     * them), an all-day one when its UTC dates `[start, start + n days)` meet the local dates.
     */
    fun keep(row: Map<String, Any?>, window: Window): Boolean {
        val begin = long(row["begin"]) ?: return false
        val end = long(row["end"]) ?: begin
        if ((long(row["allDay"]) ?: 0L) != 0L) {
            val first = Instant.ofEpochMilli(begin).atZone(ZoneOffset.UTC).toLocalDate()
            val days = maxOf(1L, ChronoUnit.DAYS.between(first, Instant.ofEpochMilli(end).atZone(ZoneOffset.UTC).toLocalDate()))
            val last = first.plusDays(days - 1)
            return !first.isAfter(window.lastDay) && !last.isBefore(window.firstDay)
        }
        if (end <= begin) return begin >= window.startMs && begin < window.endMs
        return begin < window.endMs && end > window.startMs
    }

    /**
     * The `notes` for the calendars [asked] (Review Focus 2): `gone` for ids absent from
     * [calendars] (id → visible to sync_events), `hidden` for one not visible or not synced.
     * Empty kinds are left out.
     */
    fun notes(asked: List<String>, calendars: Map<String, Pair<Boolean, Boolean>>): List<Map<String, Any>> {
        val gone = asked.filter { it !in calendars }
        val hidden = asked.filter { id -> calendars[id]?.let { !it.first || !it.second } == true }
        return buildList {
            if (gone.isNotEmpty()) add(mapOf("kind" to "gone", "items" to gone))
            if (hidden.isNotEmpty()) add(mapOf("kind" to "hidden", "items" to hidden))
        }
    }

    /**
     * An `Attendees` or `Reminders` row's own columns: the provider joins the event's columns
     * onto each `Attendees` row (seen on the API 36 emulator: `title`, `dtstart`, `rrule`,
     * `account_name`, …), and the event already carries them once, so a column [event] has is
     * dropped, except the row's own `_id` and `event_id` (P11, as for calendar columns).
     *
     * Only names present on the `Instances` row [event] are dropped (Task 8 review m2). A joined
     * column that `Instances` lacks (another provider's, or a future one) passes through as a
     * `pidroid.app:` participant property. That is harmless: it is the same event's data, shown
     * once more, and the declaration's excluded columns are still dropped by the mapper and by Rust.
     */
    fun ownColumns(rows: List<Map<String, Any?>>, event: Map<String, Any?>): List<Map<String, Any?>> =
        rows.map { row -> row.filterKeys { it == "_id" || it == "event_id" || it !in event } }

    /** P19: whether an entry of [next] bytes still fits after [used], leaving [NOTES_ROOM] below [cap]. */
    fun fits(used: Int, next: Int, cap: Int): Boolean = used.toLong() + next <= cap.toLong() - NOTES_ROOM

    /**
     * The entries of [entries] (read up to `limit + 1`, P14) a reply takes: at most [limit], and
     * none past [fits] counting [base] bytes and each entry's [size] plus its comma. The flag is
     * `truncated`: an entry was left out for either reason.
     */
    fun <T> fill(entries: List<T>, limit: Int, base: Int, cap: Int, size: (T) -> Int): Pair<List<T>, Boolean> {
        var used = base
        val kept = ArrayList<T>()
        for (e in entries) {
            if (kept.size == limit) return kept to true
            val next = size(e) + 1
            if (!fits(used, next, cap)) return kept to true
            used += next
            kept += e
        }
        return kept to false
    }

    private fun long(v: Any?): Long? = when (v) {
        is Long -> v
        is Int -> v.toLong()
        is String -> v.toLongOrNull()
        else -> null
    }
}
