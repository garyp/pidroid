package app.pidroid.trusted

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.RemoteException
import android.system.Os
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject

/**
 * What Android knows about PiDroid's processes, for the core's process record
 * (`trusted_supervisor/record.rs`, which decides what counts): the exit records Android keeps,
 * the app's state at each death of a process it was watching, its memory warnings, and the
 * phone's memory. Process names, times, sizes and Android's own words only.
 */
object ProcessFacts {
    private const val TAG = "PidroidTrusted"

    /** Death snapshots kept until the core's next reading: far more than die between two. */
    private const val MAX_DEATHS = 64

    private var app: Context? = null
    private val deaths = ArrayDeque<JSONObject>()

    @Volatile
    private var lastTrim: JSONObject? = null

    @Volatile
    private var lastLowMemoryMs: Long? = null

    /** Starts hearing Android's memory warnings; once. */
    @Synchronized
    fun install(context: Context) {
        if (app != null) return
        val application = context.applicationContext
        app = application
        application.registerComponentCallbacks(object : ComponentCallbacks2 {
            override fun onTrimMemory(level: Int) {
                lastTrim = JSONObject().put("level", level).put("atMs", System.currentTimeMillis())
            }

            @Deprecated("Android sends it still")
            override fun onLowMemory() {
                lastLowMemoryMs = System.currentTimeMillis()
            }

            override fun onConfigurationChanged(newConfig: Configuration) = Unit
        })
    }

    /**
     * Notes the app's state when [binder]'s process dies. It hears of every death, the ones
     * PiDroid causes by unbinding included; the core matches it to Android's exit record, which
     * says which it was.
     */
    fun watch(binder: IBinder) {
        try {
            binder.linkToDeath({ died() }, 0)
        } catch (e: RemoteException) {
            died()
        }
    }

    private fun died() {
        try {
            val context = app ?: return
            val state = now(context)
            synchronized(deaths) {
                deaths.addLast(state)
                while (deaths.size > MAX_DEATHS) deaths.removeFirst()
            }
        } catch (e: Exception) {
            Log.w(TAG, "no snapshot at a death: $e")
        }
    }

    /** The app's state now. */
    private fun now(context: Context): JSONObject {
        val process = ActivityManager.RunningAppProcessInfo()
        ActivityManager.getMyMemoryState(process)
        val memory = ActivityManager.MemoryInfo()
        context.getSystemService(ActivityManager::class.java).getMemoryInfo(memory)
        val where = when {
            process.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND -> "foreground"
            process.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE ->
                "background with a foreground service"
            else -> "background"
        }
        return JSONObject()
            .put("atMs", System.currentTimeMillis())
            .put("app", where)
            .put("importance", process.importance)
            .put("screenOn", context.getSystemService(PowerManager::class.java).isInteractive)
            .put("availableBytes", memory.availMem)
            .put("thresholdBytes", memory.threshold)
            .put("lowMemory", memory.lowMemory)
            .put("lastTrim", lastTrim ?: JSONObject.NULL)
            .put("lastLowMemoryMs", lastLowMemoryMs ?: JSONObject.NULL)
    }

    private fun reason(reason: Int): String = when (reason) {
        ApplicationExitInfo.REASON_ANR -> "ANR"
        ApplicationExitInfo.REASON_CRASH -> "CRASH"
        ApplicationExitInfo.REASON_CRASH_NATIVE -> "CRASH_NATIVE"
        ApplicationExitInfo.REASON_DEPENDENCY_DIED -> "DEPENDENCY_DIED"
        ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> "EXCESSIVE_RESOURCE_USAGE"
        ApplicationExitInfo.REASON_EXIT_SELF -> "EXIT_SELF"
        ApplicationExitInfo.REASON_FREEZER -> "FREEZER"
        ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "INITIALIZATION_FAILURE"
        ApplicationExitInfo.REASON_LOW_MEMORY -> "LOW_MEMORY"
        ApplicationExitInfo.REASON_OTHER -> "OTHER"
        ApplicationExitInfo.REASON_PERMISSION_CHANGE -> "PERMISSION_CHANGE"
        ApplicationExitInfo.REASON_SIGNALED -> "SIGNALED"
        ApplicationExitInfo.REASON_UNKNOWN -> "UNKNOWN"
        ApplicationExitInfo.REASON_USER_REQUESTED -> "USER_REQUESTED"
        ApplicationExitInfo.REASON_USER_STOPPED -> "USER_STOPPED"
        else -> "reason $reason"
    }

    /**
     * `{"phone","now","deaths","exits"}`: `exits` is every record Android keeps for the app, and
     * `deaths` the snapshots of the last five minutes, so that an exit record Android writes late
     * still finds its snapshot.
     */
    fun json(context: Context): String {
        install(context)
        val activity = context.getSystemService(ActivityManager::class.java)
        val memory = ActivityManager.MemoryInfo()
        activity.getMemoryInfo(memory)
        val exits = JSONArray()
        for (e in activity.getHistoricalProcessExitReasons(null, 0, 0)) {
            exits.put(
                JSONObject()
                    .put("pid", e.pid)
                    .put("process", e.processName)
                    .put("atMs", e.timestamp)
                    .put("reason", reason(e.reason))
                    .put("status", e.status)
                    .put("description", e.description ?: "")
                    .put("importance", e.importance)
                    .put("pssKb", e.pss)
                    .put("rssKb", e.rss),
            )
        }
        val snapshots = JSONArray()
        synchronized(deaths) {
            val old = System.currentTimeMillis() - 5 * 60_000
            deaths.removeAll { it.getLong("atMs") < old }
            for (d in deaths) snapshots.put(d)
        }
        return JSONObject()
            .put(
                "phone",
                JSONObject()
                    .put("model", "${Build.MANUFACTURER} ${Build.MODEL}")
                    .put("android", Build.VERSION.RELEASE)
                    .put("kernel", Os.uname().release)
                    .put("totalBytes", memory.totalMem),
            )
            .put("now", now(context))
            .put("deaths", snapshots)
            .put("exits", exits)
            .toString()
    }
}
