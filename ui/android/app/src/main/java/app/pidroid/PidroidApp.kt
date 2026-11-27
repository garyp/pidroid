package app.pidroid

import android.app.Application
import android.os.Process
import android.system.Os
import app.pidroid.core.Core

class PidroidApp : Application() {
    override fun onCreate() {
        super.onCreate()
        // The isolated HTML converter (HtmlTextService) runs this class too: it has no app data
        // and must never load the core.
        if (Process.isIsolated()) return
        // Before anything loads the library: Rust's temp files go to the app's cache dir.
        Os.setenv("TMPDIR", cacheDir.absolutePath, true)
        // The restore process (Task 10) must not open the data directory.
        if (getProcessName().endsWith(":restore")) return
        Core.init(this)
    }
}
