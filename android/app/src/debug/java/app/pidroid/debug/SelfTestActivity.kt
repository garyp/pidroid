package app.pidroid.debug

import android.app.Activity
import android.os.Bundle
import android.widget.TextView
import kotlin.concurrent.thread

/**
 * Debug build only. Handles `pidroid-debug://selftest/<suite>` (`all` or a suite name) and runs
 * the suite on a background thread; results go to logcat under `PidroidTest`.
 */
class SelfTestActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val suite = intent.data?.pathSegments?.firstOrNull() ?: "all"
        val view = TextView(this).apply { text = "Running self-tests: $suite (logcat tag PidroidTest)" }
        setContentView(view)
        val app = applicationContext
        thread(name = "selftest") {
            val done = SelfTest.run(app, suite)
            runOnUiThread { view.text = done }
        }
    }
}
