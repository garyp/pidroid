package app.pidroid.core

import android.app.Application
import android.os.SystemClock
import android.util.Log
import app.pidroid.Attachments
import app.pidroid.DebugHooks
import app.pidroid.lifecycle.UserStop
import app.pidroid.notify.AskNotifier
import app.pidroid.notify.AwakeNotifier
import org.json.JSONObject
import java.io.File

/** The once-per-process entry into the Rust core. */
object Core {
    private const val TAG = "Pidroid"

    /** True once [init] installed the core; false before, or if its key file could not be opened. */
    @Volatile
    var ready: Boolean = false
        private set

    /**
     * Installs the core: the lifecycle observer of the notifications for what waits
     * ([AskNotifier.register]), [DebugHooks.beforeInit] (the debug build may start the in-app mock),
     * the user-Stop check ([UserStop.checkAtStart]: a user Stop starts the core paused),
     * then [Native.init] on the calling (main) thread, then the foreground reports and a
     * stale awake-cap notification's removal ([AwakeNotifier.register]), then [DebugHooks.afterInit] (the debug
     * build resumes a pending self-test). Cheap: one Keystore call, and the agent
     * boots in the background. Does nothing once the core is installed.
     */
    @Synchronized
    fun init(app: Application) {
        if (ready) return
        // Before the core can report what waits: the foreground/background switch (J4).
        AskNotifier.register(app)
        // Whatever an earlier process left staged: no pick survives it, so nothing will import it.
        Attachments.emptyStaging(Attachments.stagingDir(app))
        val mockOrigin = DebugHooks.beforeInit(app)
        val config = JSONObject()
            .put("dataDir", dataDir(app).path)
            .put("cacheDir", app.cacheDir.path)
            // Picked files are staged in its `attachments-staging/` (F3).
            .put("noBackupDir", app.noBackupFilesDir.path)
            .put("paused", UserStop.checkAtStart(app))
        if (mockOrigin != null) config.put("mockOrigin", mockOrigin)
        // The debug build's own certificate, so Rust trusts its in-APK fake Anytype bridge;
        // never sent by the release build, whose core refuses the key (preflight F12).
        DebugHooks.anytypeTestPin(app)?.let { config.put("anytypeTestPin", it) }
        // Debug build only, like the pin above.
        DebugHooks.githubMockOrigin(app)?.let { config.put("githubMockOrigin", it) }
        val t0 = SystemClock.elapsedRealtimeNanos()
        val status = JSONObject(Native.init(config.toString(), HostBridge(app)))
        val ms = (SystemClock.elapsedRealtimeNanos() - t0) / 1_000_000
        ready = status.optString("status") != "failed"
        // Once per process: Native.init with its Keystore unwrap (or the first run's wrap).
        Log.i(TAG, "core init: $ms ms, $status")
        // After Native.init: reports the foreground state to the core from now on.
        AwakeNotifier.register(app)
        DebugHooks.afterInit(app)
    }

    fun dataDir(app: Application): File = File(app.filesDir, "pidroid")
}
