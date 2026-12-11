package app.pidroid.debug

import android.content.ContentResolver
import android.content.ContentUris
import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.provider.CalendarContract
import android.provider.CalendarContract.Attendees
import android.provider.CalendarContract.Calendars
import android.provider.CalendarContract.Events
import android.provider.CalendarContract.ExtendedProperties
import android.provider.CalendarContract.Reminders
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import org.json.JSONObject

/**
 * Debug build only (P20): the `calendar` self-tests' and journeys' test calendars, written
 * through the Calendar provider as a sync adapter of the local account `pidroid-test`
 * (`ACCOUNT_TYPE_LOCAL`, never synced). Needs `WRITE_CALENDAR` (the debug manifest's).
 *
 * [seed] deletes the account's calendars (and with them their events), then writes:
 *
 * - `PiDroid Test Work`: `Standup`, weekly on Thursdays 09:00 `Europe/Berlin` from 2027-01-07,
 *   `COUNT=4`, description `Room 4, bring notes`, organizer `sam@example.com`, attendee Alex
 *   `alex@example.com`, a 10-minute alert and one extended property; its 2027-01-21 occurrence
 *   moved to 10:00 (an exception) and 2027-01-28 excluded (`EXDATE`), so January has 3
 *   occurrences (H12). `Holiday`, all day on 2027-01-08. `Secret thing`, 2027-01-07 16:00,
 *   private, at `Clinic`. `Year daily`, daily 07:00 from 2027-01-01, `COUNT=366`.
 * - `PiDroid Test Personal`: `Dentist`, 2027-01-07 14:00.
 * - `PiDroid Test Hidden` (not visible): `Hidden thing`, 2027-01-07 12:00.
 *
 * Every calendar is synced and owned (H13: the picker preselects visible ones the agent may read).
 */
object CalendarSeeder {
    const val ACCOUNT = "pidroid-test"
    private val BERLIN: ZoneId = ZoneId.of("Europe/Berlin")
    private const val STANDUP_SYNC_ID = "pidroid-standup"

    /** `{"work","personal","hidden","standup"}`: the seeded calendars' and `Standup`'s ids, as text. */
    fun seed(ctx: Context): JSONObject {
        val cr = ctx.contentResolver
        cr.delete(
            sync(Calendars.CONTENT_URI),
            "${Calendars.ACCOUNT_NAME} = ? AND ${Calendars.ACCOUNT_TYPE} = ?",
            arrayOf(ACCOUNT, CalendarContract.ACCOUNT_TYPE_LOCAL),
        )
        val work = calendar(cr, "PiDroid Test Work", 0xFF3F51B5.toInt(), visible = true)
        val personal = calendar(cr, "PiDroid Test Personal", 0xFF4CAF50.toInt(), visible = true)
        val hidden = calendar(cr, "PiDroid Test Hidden", 0xFF9E9E9E.toInt(), visible = false)

        val standup = event(cr, work, "Standup", berlin("2027-01-07T09:00")) {
            put(Events.DURATION, "PT1H")
            put(Events.RRULE, "FREQ=WEEKLY;BYDAY=TH;COUNT=4")
            put(Events.EXDATE, "20270128T080000Z")
            put(Events.DESCRIPTION, "Room 4, bring notes")
            put(Events.ORGANIZER, "sam@example.com")
            put(Events._SYNC_ID, STANDUP_SYNC_ID)
        }
        insert(cr, Attendees.CONTENT_URI, ContentValues().apply {
            put(Attendees.EVENT_ID, standup)
            put(Attendees.ATTENDEE_NAME, "Alex")
            put(Attendees.ATTENDEE_EMAIL, "alex@example.com")
            put(Attendees.ATTENDEE_RELATIONSHIP, Attendees.RELATIONSHIP_ATTENDEE)
            put(Attendees.ATTENDEE_TYPE, Attendees.TYPE_REQUIRED)
            put(Attendees.ATTENDEE_STATUS, Attendees.ATTENDEE_STATUS_ACCEPTED)
        })
        insert(cr, Reminders.CONTENT_URI, ContentValues().apply {
            put(Reminders.EVENT_ID, standup)
            put(Reminders.MINUTES, 10)
            put(Reminders.METHOD, Reminders.METHOD_ALERT)
        })
        insert(cr, sync(ExtendedProperties.CONTENT_URI), ContentValues().apply {
            put(ExtendedProperties.EVENT_ID, standup)
            put(ExtendedProperties.NAME, "pidroid.test")
            put(ExtendedProperties.VALUE, "seeded")
        })
        // The 2027-01-21 occurrence moved to 10:00, written as a sync adapter writes an
        // exception: the series' `_sync_id` in `original_sync_id`, which is what the provider's
        // instance expansion uses to drop the original occurrence (AOSP CalendarInstancesHelper
        // keys a series by `_sync_id`; the CONTENT_EXCEPTION_URI insert of a local, unsynced
        // series leaves `original_sync_id` null, and the emulator then lost the series'
        // occurrences).
        event(cr, work, "Standup", berlin("2027-01-21T10:00")) {
            put(Events.DTEND, berlin("2027-01-21T11:00"))
            put(Events.DESCRIPTION, "Room 4, bring notes")
            put(Events.ORGANIZER, "sam@example.com")
            put(Events._SYNC_ID, "pidroid-standup-20270121")
            put(Events.ORIGINAL_SYNC_ID, STANDUP_SYNC_ID)
            put(Events.ORIGINAL_ID, standup)
            put(Events.ORIGINAL_INSTANCE_TIME, berlin("2027-01-21T09:00"))
            put(Events.ORIGINAL_ALL_DAY, 0)
        }
        event(cr, work, "Holiday", utc("2027-01-08T00:00")) {
            put(Events.DTEND, utc("2027-01-09T00:00"))
            put(Events.ALL_DAY, 1)
            put(Events.EVENT_TIMEZONE, "UTC")
        }
        event(cr, work, "Secret thing", berlin("2027-01-07T16:00")) {
            put(Events.DTEND, berlin("2027-01-07T17:00"))
            put(Events.ACCESS_LEVEL, Events.ACCESS_PRIVATE)
            put(Events.EVENT_LOCATION, "Clinic")
        }
        event(cr, work, "Year daily", berlin("2027-01-01T07:00")) {
            put(Events.DURATION, "PT15M")
            put(Events.RRULE, "FREQ=DAILY;COUNT=366")
        }
        event(cr, personal, "Dentist", berlin("2027-01-07T14:00")) {
            put(Events.DTEND, berlin("2027-01-07T15:00"))
        }
        event(cr, hidden, "Hidden thing", berlin("2027-01-07T12:00")) {
            put(Events.DTEND, berlin("2027-01-07T13:00"))
        }
        return JSONObject()
            .put("work", work.toString())
            .put("personal", personal.toString())
            .put("hidden", hidden.toString())
            .put("standup", standup.toString())
    }

    private fun calendar(cr: ContentResolver, name: String, color: Int, visible: Boolean): Long =
        insert(cr, sync(Calendars.CONTENT_URI), ContentValues().apply {
            put(Calendars.ACCOUNT_NAME, ACCOUNT)
            put(Calendars.ACCOUNT_TYPE, CalendarContract.ACCOUNT_TYPE_LOCAL)
            put(Calendars.NAME, name)
            put(Calendars.CALENDAR_DISPLAY_NAME, name)
            put(Calendars.CALENDAR_COLOR, color)
            put(Calendars.CALENDAR_ACCESS_LEVEL, Calendars.CAL_ACCESS_OWNER)
            put(Calendars.OWNER_ACCOUNT, ACCOUNT)
            put(Calendars.VISIBLE, if (visible) 1 else 0)
            put(Calendars.SYNC_EVENTS, 1)
            put(Calendars.CALENDAR_TIME_ZONE, BERLIN.id)
        })

    private fun event(cr: ContentResolver, calendar: Long, title: String, start: Long, more: ContentValues.() -> Unit): Long =
        insert(cr, sync(Events.CONTENT_URI), ContentValues().apply {
            put(Events.CALENDAR_ID, calendar)
            put(Events.TITLE, title)
            put(Events.DTSTART, start)
            put(Events.EVENT_TIMEZONE, BERLIN.id)
            more()
        })

    private fun insert(cr: ContentResolver, uri: Uri, values: ContentValues): Long {
        val row = cr.insert(uri, values) ?: error("the Calendar provider refused an insert into $uri")
        return ContentUris.parseId(row)
    }

    /** [uri] as the local account's sync adapter (Calendar provider guide, "Sync adapters"). */
    private fun sync(uri: Uri): Uri = uri.buildUpon()
        .appendQueryParameter(CalendarContract.CALLER_IS_SYNCADAPTER, "true")
        .appendQueryParameter(Calendars.ACCOUNT_NAME, ACCOUNT)
        .appendQueryParameter(Calendars.ACCOUNT_TYPE, CalendarContract.ACCOUNT_TYPE_LOCAL)
        .build()

    private fun berlin(local: String): Long = LocalDateTime.parse(local).atZone(BERLIN).toInstant().toEpochMilli()

    private fun utc(local: String): Long = LocalDateTime.parse(local).toInstant(ZoneOffset.UTC).toEpochMilli()
}
