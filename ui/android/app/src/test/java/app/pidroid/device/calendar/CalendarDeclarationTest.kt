package app.pidroid.device.calendar

import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** `CalendarSource` against its declaration in `core/schema/device-sources.json` (Rust reads the same file). */
class CalendarDeclarationTest {
    private val declarations = File("../../../core/schema/device-sources.json")

    /** P19: Kotlin's cap is each calendar op's declared `replyBytes`. */
    @Test
    fun reply_cap_matches_declaration() {
        val sources = JSONObject(declarations.readText()).getJSONArray("sources")
        val calendar = (0 until sources.length()).map { sources.getJSONObject(it) }
            .single { it.getString("path") == CalendarSource.path }
        val ops = calendar.getJSONObject("ops")
        // `keys()`, not `keySet()`: the compile classpath sees android.jar's older `JSONObject` first.
        val names = ops.keys().asSequence().toList()
        assertEquals(setOf("list", "events", "search", "event"), names.toSet())
        for (op in names) {
            assertEquals("$op replyBytes", CalendarSource.REPLY_BYTES, ops.getJSONObject(op).getInt("replyBytes"))
        }
    }
}
