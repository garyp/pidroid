package app.pidroid.runtime

import android.app.Service
import android.content.Intent
import android.os.IBinder
import android.os.Process
import java.io.File

/**
 * The JS runtime's process (Phase 4): `android:isolatedProcess="true"` in `:runtime`, not
 * exported, as [app.pidroid.codemode.CodemodeService]. An isolated process "has no permissions of
 * its own. The only communication with it is through the Service API" (the `<service>` element's
 * `android:isolatedProcess`).
 *
 * Task 1 (the M5 lifecycle probe) serves only [IRuntime.probe]: whether the child, bound by
 * [RuntimeClient] without `BIND_NOT_PERCEPTIBLE`, keeps the importance of the app's foreground
 * `AgentService`. Task 7 adds the runtime itself.
 */
class RuntimeService : Service() {
    private val binder = object : IRuntime.Stub() {
        override fun probe(): String {
            val adj = File("/proc/self/oom_score_adj").readText().trim()
            return "${Process.myPid()} $adj"
        }
    }

    override fun onBind(intent: Intent): IBinder = binder
}
