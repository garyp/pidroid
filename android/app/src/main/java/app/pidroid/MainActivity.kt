package app.pidroid

import android.app.Activity
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import app.pidroid.core.Native
import app.pidroid.lifecycle.UserStop
import java.util.UUID
import java.util.concurrent.Executors

/**
 * The 1b screen, framework views only: the core's status (polled every second while visible),
 * the provider key field and a test turn. This is the owner's real-key path on the device
 * build: the key goes from the field straight to Rust, never through intents or logs.
 */
class MainActivity : Activity() {
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()
    private lateinit var status: TextView
    private lateinit var result: TextView
    private lateinit var key: EditText

    private val poll = object : Runnable {
        override fun run() {
            status.text = Native.status()
            main.postDelayed(this, POLL_MS)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // No screenshots or recents thumbnails of the key field.
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        status = TextView(this)
        result = TextView(this)
        key = EditText(this).apply {
            hint = "Provider API key"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            isSaveEnabled = false // never in the saved instance state
        }
        val save = Button(this).apply {
            text = "Save key"
            setOnClickListener { saveKey() }
        }
        val send = Button(this).apply {
            text = "Send test turn"
            setOnClickListener { offMain { Native.submit("hello", UUID.randomUUID().toString()) } }
        }
        val pad = (16 * resources.displayMetrics.density).toInt()
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            listOf(status, key, save, send, result).forEach { addView(it) }
        })
    }

    override fun onResume() {
        super.onResume()
        // Opening the app undoes a user Stop (before the core unpauses).
        UserStop.clear(this)
        status.text = Native.appOpened()
        main.postDelayed(poll, POLL_MS)
    }

    override fun onPause() {
        main.removeCallbacks(poll)
        super.onPause()
    }

    override fun onDestroy() {
        worker.shutdown()
        super.onDestroy()
    }

    private fun saveKey() {
        val text = key.text.toString()
        key.text.clear()
        if (text.isEmpty()) return
        offMain { Native.setProviderKey(text) }
    }

    /** Runs the blocking [call] off the main thread and shows its JSON. */
    private fun offMain(call: () -> String) {
        result.text = "…"
        worker.execute {
            val out = call()
            main.post { result.text = out }
        }
    }

    private companion object {
        const val POLL_MS = 1000L
    }
}
