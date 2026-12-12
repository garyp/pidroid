package app.pidroid.device

import android.content.Context
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceRoutingTest {
    private class Fake(override val path: String, override val permission: String?) : DeviceSource {
        var ran = false
        override fun run(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject {
            ran = true
            error("the router does not run handlers")
        }
    }

    @Test
    fun unknown_source_is_unsupported() {
        val handlers = listOf(Fake("/device/a", null))
        assertEquals(DeviceRouting.Route.Unsupported, DeviceRouting.route("/device/b", handlers) { true })
    }

    @Test
    fun permission_off_before_handler() {
        val h = Fake("/device/a", "android.permission.X")
        val asked = mutableListOf<String>()
        val route = DeviceRouting.route("/device/a", listOf(h)) { asked += it; false }
        assertEquals(DeviceRouting.Route.PermissionOff, route)
        assertEquals(listOf("android.permission.X"), asked)
        assertFalse(h.ran)
    }

    @Test
    fun no_permission_runs() {
        val h = Fake("/device/a", null)
        val route = DeviceRouting.route("/device/a", listOf(h)) { error("no permission to check") }
        assertTrue(route is DeviceRouting.Route.Run)
        assertSame(h, (route as DeviceRouting.Route.Run).source)
    }

    @Test
    fun granted_permission_runs() {
        val h = Fake("/device/a", "android.permission.X")
        val route = DeviceRouting.route("/device/a", listOf(h)) { it == "android.permission.X" }
        assertSame(h, (route as DeviceRouting.Route.Run).source)
    }

    @Test
    fun error_text_cut_to_500() {
        assertEquals(500, DeviceRouting.errorText(IllegalArgumentException("x".repeat(900))).length)
        assertEquals("boom", DeviceRouting.errorText(IllegalStateException("boom")))
        assertEquals("java.lang.RuntimeException", DeviceRouting.errorText(RuntimeException()))
    }

    @Test
    fun security_without_permission_is_error() {
        val e = SecurityException("no")
        assertEquals(DeviceRouting.Reply.Error("no"), DeviceRouting.securityReply(null, e))
        assertEquals(DeviceRouting.Reply.Permission, DeviceRouting.securityReply("android.permission.X", e))
    }
}
