package app.pidroid

import android.app.Application
import android.system.Os
import app.pidroid.core.Core

class PidroidApp : Application() {
    override fun onCreate() {
        super.onCreate()
        // Before anything loads the library: Rust's temp files go to the app's cache dir.
        Os.setenv("TMPDIR", cacheDir.absolutePath, true)
        // The restore process (Task 10) must not open the data directory.
        if (getProcessName().endsWith(":restore")) return
        Core.init(this)
    }
}
