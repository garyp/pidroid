package app.pidroid.device.calendar

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri

/**
 * A stand-in for Android's Calendar provider (`CalendarContract.AUTHORITY`), registered with
 * Robolectric's `Robolectric.setupContentProvider`. A query on `instances/…` answers [instances]
 * and one on `calendars` answers [calendars], whatever the selection: the selection itself is
 * JVM-tested (`CalendarQueryTest`), and the real provider's SQL runs only in the device suite.
 * Every other table answers no rows. Read-only.
 */
class FakeCalendarProvider : ContentProvider() {
    override fun onCreate(): Boolean = true

    override fun query(
        uri: Uri,
        projection: Array<out String>?,
        selection: String?,
        selectionArgs: Array<out String>?,
        sortOrder: String?,
    ): Cursor = when (uri.pathSegments.firstOrNull()) {
        "instances" -> cursor(instances)
        "calendars" -> cursor(calendars)
        else -> MatrixCursor(arrayOf("_id"))
    }

    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = throw UnsupportedOperationException()
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = throw UnsupportedOperationException()
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int =
        throw UnsupportedOperationException()

    companion object {
        /** The `Instances` rows every `instances` query returns, in order. */
        @Volatile
        var instances: List<Map<String, Any?>> = emptyList()

        /** The `Calendars` rows every `calendars` query returns. */
        @Volatile
        var calendars: List<Map<String, Any?>> = emptyList()

        private fun cursor(rows: List<Map<String, Any?>>): Cursor {
            val names = rows.flatMap { it.keys }.distinct().ifEmpty { listOf("_id") }
            return MatrixCursor(names.toTypedArray()).apply {
                for (row in rows) addRow(names.map { row[it] })
            }
        }
    }
}
