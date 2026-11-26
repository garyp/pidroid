package app.pidroid

import android.app.Activity
import android.content.Intent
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
import app.pidroid.restore.Restore
import app.pidroid.shared.SafTrees
import org.json.JSONObject
import java.io.File
import java.util.UUID
import java.util.concurrent.Executors

/**
 * The 1b screen, framework views only: the core's status (polled every second while visible),
 * the provider key field, a test turn, the `/shared` trees (pick a folder with the system
 * picker, list and forget them), and export and restore (spec §7.4): "Export…" writes an
 * encrypted backup to a document the user creates; "Restore…" copies the picked backup to
 * `cacheDir/restore.age` and hands over to `RestoreActivity` in its own process. This is the owner's real-key path on the device build: the key
 * goes from the field straight to Rust, never through intents or logs.
 */
class MainActivity : Activity() {
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()
    private lateinit var status: TextView
    private lateinit var result: TextView
    private lateinit var key: EditText
    private lateinit var trees: LinearLayout
    private lateinit var backupPass: EditText

    /** The passphrase typed when "Export…" was pressed, until the document is created. */
    private var exportPass: String? = null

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
        val pick = Button(this).apply {
            text = "Pick folder"
            setOnClickListener { startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), PICK_TREE) }
        }
        trees = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        backupPass = EditText(this).apply {
            hint = "Backup passphrase (for Export)"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            isSaveEnabled = false
        }
        val export = Button(this).apply {
            text = "Export…"
            setOnClickListener { startExport() }
        }
        val restore = Button(this).apply {
            text = "Restore…"
            setOnClickListener {
                startActivityForResult(
                    Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*"),
                    PICK_RESTORE,
                )
            }
        }
        val pad = (16 * resources.displayMetrics.density).toInt()
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            listOf(status, key, save, send, pick, trees, backupPass, export, restore, result).forEach { addView(it) }
        })
        showTrees()
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val uri = data?.data
        if (requestCode == EXPORT_TO) {
            val pass = exportPass
            exportPass = null
            if (resultCode == RESULT_OK && uri != null && pass != null) export(uri, pass)
            return
        }
        if (requestCode == PICK_RESTORE) {
            if (resultCode == RESULT_OK && uri != null) restore(uri)
            return
        }
        if (requestCode != PICK_TREE || resultCode != RESULT_OK || uri == null) return
        offMain {
            // Registered first (Kotlin names it), then granted read in Rust; without a running
            // agent the pick is undone.
            val added = SafTrees.add(this, uri)
            val out = Native.addSharedTree(added.name)
            // Only a new registration is undone; a re-pick leaves the registered tree alone.
            if (added.fresh && JSONObject(out).has("error")) SafTrees.forget(this, added.name)
            treeReply("picked ${added.name}", out)
        }
    }

    /** Takes the passphrase from its field, then asks the user where to save the backup. */
    private fun startExport() {
        val pass = backupPass.text.toString()
        backupPass.text.clear()
        if (pass.isEmpty()) {
            result.text = "type a backup passphrase first"
            return
        }
        exportPass = pass
        startActivityForResult(
            Intent(Intent.ACTION_CREATE_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType("application/octet-stream")
                .putExtra(Intent.EXTRA_TITLE, "pidroid-backup.age"),
            EXPORT_TO,
        )
    }

    /**
     * Exports to a file in the cache dir (Rust writes paths), then copies it to [uri]. The
     * archive is encrypted; the cache copy is deleted either way.
     */
    private fun export(uri: android.net.Uri, pass: String) {
        offMain {
            val tmp = File(cacheDir, "export.age")
            try {
                val out = Native.exportTo(tmp.path, pass)
                if (!JSONObject(out).has("error")) {
                    contentResolver.openOutputStream(uri, "wt")!!.use { o -> tmp.inputStream().use { it.copyTo(o) } }
                }
                out
            } finally {
                tmp.delete()
            }
        }
    }

    /** Copies the picked backup to `cacheDir/restore.age` and starts the restore (this process exits). */
    private fun restore(uri: android.net.Uri) {
        offMain {
            val copy = File(cacheDir, "restore.age")
            try {
                contentResolver.openInputStream(uri)!!.use { i -> copy.outputStream().use { i.copyTo(it) } }
            } catch (e: Throwable) {
                copy.delete() // no partial copy left behind
                throw e
            }
            Restore.begin(this, copy)
            "restoring"
        }
    }

    /** One row per `/shared` tree: its name and a Forget button. */
    private fun showTrees() {
        trees.removeAllViews()
        for (name in SafTrees.all(this).keys) {
            trees.addView(LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                addView(TextView(context).apply { text = "/shared/$name" })
                addView(Button(context).apply {
                    text = "Forget"
                    setOnClickListener { forgetTree(name) }
                })
            })
        }
    }

    /** Revokes the tree's grants in Rust, then unregisters it (only if Rust could revoke). */
    private fun forgetTree(name: String) {
        offMain {
            val out = Native.forgetSharedTree(name)
            if (!JSONObject(out).has("error")) SafTrees.forget(this, name)
            treeReply("forgot $name", out)
        }
    }

    /** The result line of a tree change; refreshes the list on the main thread. */
    private fun treeReply(done: String, out: String): String {
        main.post { showTrees() }
        val o = JSONObject(out)
        return when {
            o.optBoolean("notRunning") -> "open the app with a key first"
            o.has("error") -> o.getString("error")
            else -> done
        }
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

    /** Runs the blocking [call] off the main thread and shows its JSON, or the error it threw. */
    private fun offMain(call: () -> String) {
        result.text = "…"
        worker.execute {
            val out = try {
                call()
            } catch (e: Exception) {
                // E.g. a SecurityException from the picker's URI: shown, never fatal.
                main.post { showTrees() }
                "error: $e"
            }
            main.post { result.text = out }
        }
    }

    private companion object {
        const val POLL_MS = 1000L
        const val PICK_TREE = 1
        const val EXPORT_TO = 2
        const val PICK_RESTORE = 3
    }
}
