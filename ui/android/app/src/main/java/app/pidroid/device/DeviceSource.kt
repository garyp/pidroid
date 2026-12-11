package app.pidroid.device

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.pm.PackageManager
import androidx.core.content.ContextCompat
import app.pidroid.ResumedActivity
import app.pidroid.device.calendar.CalendarSource
import org.json.JSONException
import org.json.JSONObject

/**
 * One declared device source (`core/schema/device-sources*.json`): a fixed handler Rust calls
 * through `HostBridge.deviceCall` after it validated and authorized the call. Kotlin takes no
 * URI, column, selection or sort from [args]; each handler runs fixed code.
 */
interface DeviceSource {
    /** The declared source path, e.g. `/device/notify`. */
    val path: String
    /** The Android runtime permission the source needs (the declaration's `androidPermission.name`), if any. */
    val permission: String?
    /** Runs [op] with [args]; returns the op's result or throws what [DeviceSources.call] maps. */
    fun run(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject
}

/** `/device/share`, op `share`: the Sharesheet, or a notification when no activity is resumed. */
object ShareSource : DeviceSource {
    override val path = "/device/share"
    override val permission: String? = null
    override fun run(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject {
        require(op == "share") { "unknown device op" }
        return JSONObject().put("shown", DeviceProvider.share(ctx, args, foreground))
    }
}

/** `/device/notify`, op `post`: an agent notification. */
object NotifySource : DeviceSource {
    override val path = "/device/notify"
    override val permission: String? = null
    override fun run(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject {
        require(op == "post") { "unknown device op" }
        return JSONObject().put("shown", DeviceProvider.notify(ctx, args))
    }
}

/** `/device/open`, op `open`: a link's VIEW intent, or a notification when no activity is resumed. */
object OpenSource : DeviceSource {
    override val path = "/device/open"
    override val permission: String? = null
    override fun run(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject {
        require(op == "open") { "unknown device op" }
        return JSONObject().put("shown", DeviceProvider.open(ctx, args, foreground))
    }
}

/** Every handler, behind the one permission check. */
object DeviceSources {
    val all: List<DeviceSource> = listOf(ShareSource, NotifySource, OpenSource, CalendarSource)

    /**
     * Runs op [op] of [source]: `{"error":"unsupported"}` for an undeclared source,
     * `{"error":"permission"}` when its Android permission is off (checked before the handler)
     * or the handler's [SecurityException] says so, else the handler's result; a bad argument,
     * JSON or missing app is `{"error": text}`. Rust reads these replies (`device/result.rs`).
     */
    fun call(ctx: Context, source: String, op: String, args: JSONObject, foreground: Boolean): JSONObject {
        val handler = when (
            val route = DeviceRouting.route(source, all) {
                ContextCompat.checkSelfPermission(ctx, it) == PackageManager.PERMISSION_GRANTED
            }
        ) {
            DeviceRouting.Route.Unsupported -> return reply("unsupported")
            DeviceRouting.Route.PermissionOff -> return reply("permission")
            is DeviceRouting.Route.Run -> route.source
        }
        return try {
            handler.run(ctx, op, args, foreground)
        } catch (e: IllegalArgumentException) {
            reply(DeviceRouting.errorText(e))
        } catch (e: JSONException) {
            reply(DeviceRouting.errorText(e))
        } catch (e: ActivityNotFoundException) {
            reply(DeviceRouting.errorText(e))
        } catch (e: SecurityException) {
            when (val r = DeviceRouting.securityReply(handler.permission, e)) {
                DeviceRouting.Reply.Permission -> reply("permission")
                is DeviceRouting.Reply.Error -> reply(r.text)
            }
        }
    }

    /** The declared `(path, permission)` of every handler, for the consistency self-test. */
    fun describe(): List<Pair<String, String?>> = all.map { it.path to it.permission }

    private fun reply(error: String): JSONObject = JSONObject().put("error", error)
}
