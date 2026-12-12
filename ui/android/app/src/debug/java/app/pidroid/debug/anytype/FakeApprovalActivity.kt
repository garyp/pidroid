package app.pidroid.debug.anytype

import android.app.Activity
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

/**
 * Debug build only (journey J47): the fake bridge's approval screen, on the action
 * `io.anytype.apibridge.APPROVE` that `AnytypeBridge.approvalIntent()` starts for a result. One
 * `Allow` button, armed [ARM_MS] after the screen shows (as Anytype's consent screen arms its
 * own); a tap approves the fake ([FakeBridgeService], debug op `anytypeFake approve`) and
 * returns `RESULT_OK`. Back returns `RESULT_CANCELED` and approves nothing.
 */
class FakeApprovalActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setResult(RESULT_CANCELED)
        val pad = (24 * resources.displayMetrics.density).toInt()
        val allow = Button(this).apply {
            text = "Allow"
            isEnabled = false
            setOnClickListener {
                isEnabled = false
                try {
                    FakeBridgeService.fake("approve")
                    setResult(RESULT_OK)
                } catch (e: Exception) {
                    Log.w("Pidroid", "anytype fake: ${e.message}")
                }
                finish()
            }
        }
        setContentView(
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                setPadding(pad, pad, pad, pad)
                addView(TextView(this@FakeApprovalActivity).apply { text = "Fake Anytype bridge (debug build)" })
                addView(allow)
            },
        )
        allow.postDelayed({ if (!isFinishing) allow.isEnabled = true }, ARM_MS)
    }

    private companion object {
        const val ARM_MS = 600L
    }
}
