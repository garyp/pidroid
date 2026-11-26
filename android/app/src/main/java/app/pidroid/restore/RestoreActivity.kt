package app.pidroid.restore

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Process
import android.text.InputType
import android.util.Log
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import app.pidroid.DebugHooks
import app.pidroid.MainActivity
import app.pidroid.core.Core
import app.pidroid.core.Native
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

/**
 * Restore runs only in the `:restore` process, after the main process has shut down (O12): the
 * main process closes its core ([Native.shutdown], bounded by the 15 s close timeout), starts
 * [RestoreActivity] and exits. The `:restore` process never inits the core (`PidroidApp`);
 * `Native.inspectArchive` and `Native.restore` need no `App`. The data dir lock is the only
 * guard: if something starts the main process meanwhile, the restore fails `Locked`.
 */
object Restore {
    const val EXTRA_ARCHIVE = "archive"

    /** Debug build only: fills the passphrase and confirms at once (the self-test). */
    const val EXTRA_DEBUG_PASSPHRASE = "debugPassphrase"

    /**
     * Shuts the core down, starts [RestoreActivity] for [archive] (a copy the activity deletes
     * when it is done) and kills this process. Blocks up to the close timeout: call it off the
     * main thread. Does not return.
     */
    fun begin(ctx: Context, archive: File, debugPassphrase: String? = null) {
        Log.i(TAG, "restore: shutdown ${Native.shutdown()}")
        val intent = Intent(ctx, RestoreActivity::class.java)
            .putExtra(EXTRA_ARCHIVE, archive.path)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        debugPassphrase?.let { intent.putExtra(EXTRA_DEBUG_PASSPHRASE, it) }
        ctx.startActivity(intent)
        Process.killProcess(Process.myPid())
    }

    internal const val TAG = "Pidroid"
}

/**
 * Asks for the archive's passphrase, shows what a restore would bring back
 * (`Native.inspectArchive`: the databases, the file count and the `always` grants; the 1c
 * trusted card's data), and on "Replace all data" runs `Native.restore`, deletes the archive
 * copy, relaunches [MainActivity] and exits. "Cancel" deletes the copy and goes back too.
 */
class RestoreActivity : Activity() {
    private lateinit var archive: File
    private lateinit var pass: EditText
    private lateinit var summary: TextView
    private lateinit var replace: Button
    private lateinit var cancel: Button

    /** The passphrase the shown summary was inspected with; "Replace all data" uses it. */
    private var inspectedWith: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        archive = File(intent.getStringExtra(Restore.EXTRA_ARCHIVE) ?: run { finish(); return })
        pass = EditText(this).apply {
            hint = "Backup passphrase"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            isSaveEnabled = false
        }
        summary = TextView(this)
        val inspect = Button(this).apply {
            text = "Check backup"
            setOnClickListener { inspect(pass.text.toString()) }
        }
        replace = Button(this).apply {
            text = "Replace all data"
            isEnabled = false
            setOnClickListener { inspectedWith?.let { restore(it) } }
        }
        cancel = Button(this).apply {
            text = "Cancel"
            setOnClickListener { leave() }
        }
        val pad = (16 * resources.displayMetrics.density).toInt()
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            addView(TextView(context).apply {
                text = "Restore replaces all of PiDroid's data with the backup's. The provider key and other secrets stay as they are."
            })
            listOf(pass, inspect, summary, replace, cancel).forEach { addView(it) }
        })
        // Only on the first create: a recreate must not start a second inspect and restore.
        if (savedInstanceState == null) DebugHooks.restorePassphrase(intent)?.let { auto(it) }
    }

    /** `Native.inspectArchive` off the main thread; shows the result. */
    private fun inspect(passphrase: String) {
        if (passphrase.isEmpty()) return
        replace.isEnabled = false
        cancel.isEnabled = false
        inspectedWith = null
        summary.text = "Checking…"
        thread(name = "restore-inspect") {
            clearInspectLeftovers()
            val out = JSONObject(Native.inspectArchive(archive.path, passphrase))
            runOnUiThread {
                cancel.isEnabled = true
                if (out.has("error")) {
                    summary.text = "Cannot restore: ${out.getString("error")}"
                } else {
                    summary.text = describe(out)
                    inspectedWith = passphrase
                    replace.isEnabled = true
                }
            }
        }
    }

    /** `Native.restore` off the main thread; on success, back to the app. */
    private fun restore(passphrase: String) {
        replace.isEnabled = false
        cancel.isEnabled = false
        summary.text = "Restoring…"
        thread(name = "restore") {
            val out = JSONObject(Native.restore(dataDir().path, archive.path, passphrase))
            if (out.has("error")) {
                runOnUiThread {
                    summary.text = "Restore failed: ${out.getString("error")}"
                    cancel.isEnabled = true
                }
            } else {
                runOnUiThread { leave() }
            }
        }
    }

    /** Debug build only: inspect and replace at once with [passphrase], then back to the app. */
    private fun auto(passphrase: String) {
        thread(name = "restore-auto") {
            clearInspectLeftovers()
            val inspected = JSONObject(Native.inspectArchive(archive.path, passphrase))
            val out = if (inspected.has("error")) inspected
            else JSONObject(Native.restore(dataDir().path, archive.path, passphrase))
            DebugHooks.restoreFinished("inspect $inspected; restore $out")
            runOnUiThread { leave() }
        }
    }

    /** Deletes the archive copy, relaunches [MainActivity] (the main process) and exits. */
    private fun leave() {
        archive.delete()
        startActivity(
            Intent(this, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK),
        )
        finish()
        Process.killProcess(Process.myPid())
    }

    /**
     * Deletes `cacheDir/pidroid-inspect-*` dirs an earlier inspect left behind (say this process
     * was killed mid-inspect); `inspectArchive` stages there (TMPDIR = cacheDir).
     */
    private fun clearInspectLeftovers() {
        cacheDir.listFiles { f -> f.name.startsWith("pidroid-inspect-") }?.forEach { it.deleteRecursively() }
    }

    /** The data dir (this process never inits the core; `Core.dataDir` only names the path). */
    private fun dataDir() = Core.dataDir(application)

    private fun describe(o: JSONObject): String {
        val dbs = o.getJSONArray("databases").let { a -> (0 until a.length()).map { a.getString(it) } }
        val grants = o.getJSONArray("grants").let { a ->
            (0 until a.length()).map { a.getJSONObject(it) }
                .map { "  ${it.getString("mode")} ${it.getString("capability")} on ${it.getString("target")}" }
        }
        return buildString {
            appendLine("Databases: ${dbs.joinToString()}")
            appendLine("Files: ${o.getLong("files")}")
            appendLine("Permissions restored (always): ${if (grants.isEmpty()) "none" else ""}")
            grants.forEach { appendLine(it) }
        }
    }
}
