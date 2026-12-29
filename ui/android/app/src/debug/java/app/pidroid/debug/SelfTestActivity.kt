package app.pidroid.debug

import android.app.Activity
import android.os.Bundle
import android.widget.TextView
import app.pidroid.DebugHooks
import java.io.File
import kotlin.concurrent.thread

/**
 * Debug build only. Handles `pidroid-debug://selftest/<suite>` (`all` or a suite name) and runs
 * the suite on a background thread; results go to logcat under `PidroidTest`. Handles
 * `pidroid-debug://resume` by doing nothing: it starts the process without MainActivity, so a
 * pending self-test (`user_stop_pauses`) continues in a start that is not an app open.
 * `pidroid-debug://github-mock?port=N` sends the app's GitHub traffic to 127.0.0.1:N from the next
 * process start (`scripts/emulator/mock-github.mjs`); without a port, back to github.com.
 * `pidroid-debug://ui-go` lets the UI journeys run from the next app start
 * (`ui/integration_test/app_test.dart`): all of them, or with `?only=<test>,<test>` those.
 */
class SelfTestActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (intent.data?.host == "resume") {
            // Only starts the process: a pending self-test continues on its own.
            setContentView(TextView(this).apply { text = "Resuming a self-test (logcat tag PidroidTest)" })
            return
        }
        if (intent.data?.host == "github-mock") {
            val port = intent.data?.getQueryParameter("port")?.toIntOrNull() ?: 0
            getSharedPreferences(DebugHooks.PREFS, MODE_PRIVATE).edit()
                .putInt(DebugHooks.GITHUB_MOCK_PORT, port).commit()
            setContentView(TextView(this).apply { text = "GitHub mock port $port. Restart the app to apply it." })
            return
        }
        if (intent.data?.host == "ui-go") {
            File(filesDir, "selftest/ui-go").apply { parentFile?.mkdirs() }
                .writeText(intent.data?.getQueryParameter("only").orEmpty())
            setContentView(TextView(this).apply { text = "UI journeys may start" })
            return
        }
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
