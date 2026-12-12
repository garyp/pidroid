package app.pidroid.device.calendar

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.provider.CalendarContract
import androidx.annotation.VisibleForTesting
import app.pidroid.device.DeviceSource
import java.time.Instant
import java.time.ZoneId
import org.json.JSONArray
import org.json.JSONObject

/**
 * `/device/calendar` (design "Kotlin: `CalendarSource`"): the four read ops over Android's
 * Calendar provider, each one fixed query shape with Rust's validated arguments `?`-bound,
 * projection `null` (every column, B27), and rows mapped by [JsCalendarMapper].
 *
 * - `list`: every calendar on the device, as JMAP `Calendar`s; Rust keeps the allowed ones and
 *   counts the rest into `notAllowed` (B19).
 * - `events`, `search`: the `Instances` of the calendars Rust passes in `calendars`, visible and
 *   synced only (H13), in the window widened by 14 hours, kept by [CalendarQuery.keep] (P34),
 *   sorted `begin, event_id`, at most `limit` (P14); `search` adds the provider's search URI or
 *   `LIKE` ([searchMode], P13). An exception row is mapped with its series' `Events` row
 *   (Task 3 Decision 4). Calendars named but gone or hidden come back as `notes`.
 * - `event`: the occurrence `(event_id = ? OR original_id = ?) AND calendar_id = ?` in a visible,
 *   synced calendar whose `begin` is the argument's (P15, H13), with its `Attendees`, `Reminders`
 *   and `ExtendedProperties` rows; none is an error that says why ([CalendarQuery.noEvent]).
 *
 * A list reply stops before [REPLY_BYTES] less the notes' room, measured as the `JSONObject`
 * text it is sent as (P19, H14), and sets `truncated`. A null cursor is
 * `{"error": "No calendar provider on this device."}`.
 */
object CalendarSource : DeviceSource {
    override val path = "/device/calendar"
    override val permission: String = Manifest.permission.READ_CALENDAR

    /** Every op's declared `replyBytes` (`core/schema/device-sources.json`, P19). */
    const val REPLY_BYTES = 1_048_576

    /** The declaration's `excludeColumns` (B40); Rust drops them again at any depth. */
    val EXCLUDE: List<String> = listOf(
        "cal_sync*", "sync_data*", "_sync_id", "dirty", "mutators", "deleted", "lastSynced", "original_sync_id",
        "canPartiallyUpdate",
    )

    const val NO_PROVIDER = "No calendar provider on this device."

    private const val DEFAULT_LIMIT = 50
    private const val MAX_LIMIT = 200
    private const val DAY_MS = 86_400_000L
    private const val ORDER = "begin ASC, event_id ASC"

    /** How `search` finds events (P13). */
    @VisibleForTesting
    @Volatile
    var searchMode: SearchMode = SearchMode.PROVIDER

    /** The device zone dates are read in (P12, P34); the self-tests set fixed zones. */
    @VisibleForTesting
    @Volatile
    var zone: () -> ZoneId = { ZoneId.systemDefault() }

    /** A query gave no cursor: there is no Calendar provider. */
    private class NoProvider : Exception()

    override fun run(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject = try {
        when (op) {
            "list" -> list(ctx, args)
            "events" -> occurrences(ctx, args, search = false)
            "search" -> occurrences(ctx, args, search = true)
            "event" -> event(ctx, args)
            else -> throw IllegalArgumentException("unknown device op")
        }
    } catch (_: NoProvider) {
        JSONObject().put("error", NO_PROVIDER)
    }

    private fun list(ctx: Context, args: JSONObject): JSONObject {
        onlyKeys(args)
        val calendars = rows(ctx, CalendarContract.Calendars.CONTENT_URI, null, null, "_id ASC")
            .map { JSONObject(JsCalendarMapper.calendar(it, EXCLUDE)) }
        val (kept, truncated) = CalendarQuery.fill(calendars, Int.MAX_VALUE, base("calendars"), REPLY_BYTES, ::bytes)
        return JSONObject()
            .put("calendars", JSONArray(kept))
            .put("truncated", truncated)
            .put("notes", JSONArray())
    }

    private fun occurrences(ctx: Context, args: JSONObject, search: Boolean): JSONObject {
        if (search) onlyKeys(args, "query", "from", "to", "calendars", "limit") else onlyKeys(args, "from", "to", "calendars", "limit")
        val ids = CalendarQuery.checkIds(strings(args, "calendars"))
        val limit = limit(args)
        val query = if (search) text(args, "query") ?: throw IllegalArgumentException("query is required") else null
        val from = text(args, "from")
        val to = text(args, "to")
        require(search || (from != null && to != null)) { "from and to are required" }
        val window = CalendarQuery.window(from, to, zone(), Instant.now())

        val like = query?.takeIf { searchMode == SearchMode.LIKE }
        val (selection, selectionArgs) = CalendarQuery.selection(ids, like)
        val uri = (if (query != null && like == null) CalendarContract.Instances.CONTENT_SEARCH_URI else CalendarContract.Instances.CONTENT_URI)
            .buildUpon()
            .also {
                ContentUris.appendId(it, window.queryBeginMs)
                ContentUris.appendId(it, window.queryEndMs)
                if (query != null && like == null) it.appendPath(query)
            }
            .build()
        // limit + 1 kept rows: the extra one only sets `truncated` (P14).
        val found = rows(ctx, uri, selection, selectionArgs, ORDER, stopAt = limit + 1) { CalendarQuery.keep(it, window) }
        val series = seriesRows(ctx, found)
        val events = found.map { row ->
            JSONObject(JsCalendarMapper.event(row, emptyList(), emptyList(), emptyList(), EXCLUDE, series[originalId(row)]))
        }
        val notes = CalendarQuery.notes(ids, calendarStates(ctx, ids))
        val (kept, truncated) = CalendarQuery.fill(events, limit, base("events", notes), REPLY_BYTES, ::bytes)
        return JSONObject()
            .put("events", JSONArray(kept))
            .put("truncated", truncated)
            .put("notes", JSONArray(notes.map { JSONObject(it) }))
    }

    private fun event(ctx: Context, args: JSONObject): JSONObject {
        onlyKeys(args, "calendarId", "eventId", "begin")
        val calendarId = id(args, "calendarId")
        val eventId = id(args, "eventId")
        val begin = CalendarQuery.instant(text(args, "begin") ?: throw IllegalArgumentException("begin is required"), zone()).toEpochMilli()
        val uri = CalendarContract.Instances.CONTENT_URI.buildUpon()
            .also {
                ContentUris.appendId(it, begin - DAY_MS)
                ContentUris.appendId(it, begin + DAY_MS)
            }
            .build()
        val (selection, selectionArgs) = CalendarQuery.eventSelection(calendarId, eventId)
        val row = rows(ctx, uri, selection, selectionArgs, ORDER, stopAt = 1) { (it["begin"] as? Long) == begin }.firstOrNull()
            ?: throw IllegalArgumentException(CalendarQuery.noEvent(calendarId, eventId, calendarStates(ctx, listOf(calendarId))))
        val own = arrayOf((row["event_id"] ?: throw IllegalArgumentException("event row has no id")).toString())
        val attendees = CalendarQuery.ownColumns(rows(ctx, CalendarContract.Attendees.CONTENT_URI, "event_id = ?", own, "_id ASC"), row)
        val reminders = CalendarQuery.ownColumns(rows(ctx, CalendarContract.Reminders.CONTENT_URI, "event_id = ?", own, "_id ASC"), row)
        val extended = rows(ctx, CalendarContract.ExtendedProperties.CONTENT_URI, "event_id = ?", own, "_id ASC")
        val series = seriesRows(ctx, listOf(row))[originalId(row)]
        val mapped = JsCalendarMapper.event(row, attendees, reminders, extended, EXCLUDE, series)
        return JSONObject().put("event", JSONObject(mapped))
    }

    /** The series `Events` row of each exception in [rows] (`original_id` set), by id. */
    private fun seriesRows(ctx: Context, rows: List<Map<String, Any?>>): Map<String, Map<String, Any?>> {
        val ids = rows.mapNotNull(::originalId).distinct()
        if (ids.isEmpty()) return emptyMap()
        val selection = "_id IN (${ids.joinToString(",") { "?" }})"
        return rows(ctx, CalendarContract.Events.CONTENT_URI, selection, ids.toTypedArray(), "_id ASC")
            .associateBy { it["_id"].toString() }
    }

    private fun flag(v: Any?): Boolean = (v as? Long ?: 0L) != 0L

    private fun originalId(row: Map<String, Any?>): String? = row["original_id"]?.toString()

    /** The calendars [ids] that exist: id → (visible, sync_events). */
    private fun calendarStates(ctx: Context, ids: List<String>): Map<String, Pair<Boolean, Boolean>> {
        val selection = "_id IN (${ids.joinToString(",") { "?" }})"
        return rows(ctx, CalendarContract.Calendars.CONTENT_URI, selection, ids.toTypedArray(), "_id ASC")
            .associate { it["_id"].toString() to (flag(it["visible"]) to flag(it["sync_events"])) }
    }

    /**
     * The rows of a projection-`null` query, every column by its `Cursor.getType`, that pass
     * [keep], at most [stopAt]. A null cursor throws [NoProvider].
     */
    private fun rows(
        ctx: Context,
        uri: Uri,
        selection: String?,
        selectionArgs: Array<String>?,
        order: String,
        stopAt: Int = Int.MAX_VALUE,
        keep: (Map<String, Any?>) -> Boolean = { true },
    ): List<Map<String, Any?>> {
        val cursor = ctx.contentResolver.query(uri, null, selection, selectionArgs, order) ?: throw NoProvider()
        return cursor.use { c ->
            val out = ArrayList<Map<String, Any?>>()
            val names = c.columnNames
            while (out.size < stopAt && c.moveToNext()) {
                val row = HashMap<String, Any?>(names.size)
                for (i in names.indices) row[names[i]] = value(c, i)
                if (keep(row)) out += row
            }
            out
        }
    }

    private fun value(c: Cursor, i: Int): Any? = when (c.getType(i)) {
        Cursor.FIELD_TYPE_NULL -> null
        Cursor.FIELD_TYPE_INTEGER -> c.getLong(i)
        Cursor.FIELD_TYPE_FLOAT -> c.getDouble(i)
        Cursor.FIELD_TYPE_BLOB -> c.getBlob(i)
        else -> c.getString(i)
    }

    /** The reply's size before its entries: the object with an empty list, `truncated` and [notes]. */
    private fun base(list: String, notes: List<Map<String, Any>> = emptyList()): Int =
        bytes(JSONObject().put(list, JSONArray()).put("truncated", false).put("notes", JSONArray(notes.map { JSONObject(it) })))

    /** [o]'s size as sent: `JSONObject`'s text in UTF-8 (H14). */
    private fun bytes(o: JSONObject): Int = o.toString().toByteArray(Charsets.UTF_8).size

    /** Refuses a key outside [allowed] (design "What a handler may do"). */
    private fun onlyKeys(args: JSONObject, vararg allowed: String) {
        for (key in args.keys()) require(key in allowed) { "unknown argument $key" }
    }

    private fun text(args: JSONObject, key: String): String? {
        if (!args.has(key) || args.isNull(key)) return null
        return args.get(key) as? String ?: throw IllegalArgumentException("$key must be text")
    }

    private fun id(args: JSONObject, key: String): String {
        val v = text(args, key) ?: throw IllegalArgumentException("$key is required")
        require(CalendarQuery.decimal(v)) { "$key must be a decimal id" }
        return v
    }

    private fun strings(args: JSONObject, key: String): List<String> {
        val a = args.optJSONArray(key) ?: throw IllegalArgumentException("$key must list ids")
        return (0 until a.length()).map { a.get(it) as? String ?: throw IllegalArgumentException("$key must hold ids as text") }
    }

    /** `limit` re-checked: a whole number from 1 to 200, default 50. */
    private fun limit(args: JSONObject): Int {
        if (!args.has("limit")) return DEFAULT_LIMIT
        val n = when (val v = args.get("limit")) {
            is Int -> v.toLong()
            is Long -> v
            else -> throw IllegalArgumentException("limit must be a whole number")
        }
        require(n in 1..MAX_LIMIT) { "limit must be from 1 to $MAX_LIMIT" }
        return n.toInt()
    }
}
