package app.pidroid.device

import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * Every handler matches a release declaration and the reverse: [DeviceSources.describe] equals the
 * `(path, androidPermission.name)` of each source in `core/schema/device-sources.json`, as a set.
 * Rust includes that file as its release declarations (`device/decl.rs` `RELEASE`; the core's
 * `deviceSources` debug op prints exactly these two fields), so a source added on one side only fails here.
 */
class DeviceSourcesDeclarationTest {
    @Test
    fun handlers_match_declarations() {
        val sources = JSONObject(File("../../../core/schema/device-sources.json").readText()).getJSONArray("sources")
        val declared = (0 until sources.length()).map { sources.getJSONObject(it) }.map {
            it.getString("path") to it.optJSONObject("androidPermission")?.getString("name")
        }
        val handled = DeviceSources.describe()
        assertEquals("declared $declared, handled $handled", declared.size, handled.size)
        assertEquals("declared $declared, handled $handled", declared.toSet(), handled.toSet())
    }
}
