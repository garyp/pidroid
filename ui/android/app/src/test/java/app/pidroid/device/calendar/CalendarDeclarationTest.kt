package app.pidroid.device.calendar

import app.pidroid.JsonText
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test

/** `CalendarSource` against its declaration in `core/schema/device-sources.json` (Rust reads the same file). */
class CalendarDeclarationTest {
    private val declarations = File("../../../core/schema/device-sources.json")

    /** P19: Kotlin's cap is each calendar op's declared `replyBytes`. */
    @Test
    fun reply_cap_matches_declaration() {
        val root = JsonText.parse(declarations.readText()) as Map<*, *>
        val calendar = (root["sources"] as List<*>).map { it as Map<*, *> }.single { it["path"] == CalendarSource.path }
        val ops = calendar["ops"] as Map<*, *>
        assertEquals(setOf("list", "events", "search", "event"), ops.keys)
        for ((op, decl) in ops) {
            assertEquals("$op replyBytes", CalendarSource.REPLY_BYTES.toLong(), (decl as Map<*, *>)["replyBytes"])
        }
    }
}
