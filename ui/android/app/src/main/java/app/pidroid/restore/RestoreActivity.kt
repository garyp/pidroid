package app.pidroid.restore

import android.content.Context
import android.content.Intent
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.os.Process
import android.text.InputType
import android.util.Log
import android.view.Gravity
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.viewModels
import androidx.lifecycle.LiveData
import androidx.lifecycle.MutableLiveData
import androidx.lifecycle.ViewModel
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

/** What [RestoreActivity] shows; [RestoreViewModel] holds it across recreates. */
sealed interface RestoreState {
    data object Idle : RestoreState
    data object Checking : RestoreState

    /**
     * The archive was inspected: [summary] is what it would restore, [digest] the archive's
     * SHA-256 the user is shown it for, [passphrase] the one it was inspected with. "Replace
     * all data" restores with both. Not a data class: `toString` must not print the passphrase.
     */
    class Checked(val summary: String, val digest: String, val passphrase: String) : RestoreState {
        override fun toString() = "Checked(digest=$digest)"
    }

    data object Restoring : RestoreState

    /** A check or a restore failed; [message] is the core's readable text. */
    data class Failed(val message: String) : RestoreState
    data object Done : RestoreState
}

/**
 * Runs `Native.inspectArchive` and `Native.restore` on a background thread and posts
 * [RestoreState]. It survives a recreate (rotation), so a running job keeps going and its
 * result reaches the new activity. The `:restore` process never inits the core; these calls
 * need none. A call while a job runs is ignored.
 */
class RestoreViewModel : ViewModel() {
    private val _state = MutableLiveData<RestoreState>(RestoreState.Idle)
    val state: LiveData<RestoreState> = _state

    /** Debug build only: the self-test's inspect-then-restore run (set on the first create). */
    var auto = false

    private val busy get() = _state.value.let { it is RestoreState.Checking || it is RestoreState.Restoring }

    fun inspect(archive: File, passphrase: String) {
        if (busy || passphrase.isEmpty()) return
        _state.value = RestoreState.Checking
        worker("restore-inspect") {
            val out = JSONObject(Native.inspectArchive(archive.path, passphrase))
            if (out.has("error")) failed("inspect", out)
            else RestoreState.Checked(describe(out), out.getString("digest"), passphrase)
        }
    }

    /** Restores the [RestoreState.Checked] archive with its passphrase and digest. */
    fun restore(dataDir: File, archive: File) {
        val checked = _state.value as? RestoreState.Checked ?: return
        _state.value = RestoreState.Restoring
        worker("restore") {
            val out = JSONObject(Native.restore(dataDir.path, archive.path, checked.passphrase, checked.digest))
            if (out.has("error")) failed("restore", out) else RestoreState.Done
        }
    }

    private fun failed(what: String, out: JSONObject): RestoreState {
        Log.e(Restore.TAG, "$what failed: ${out.getString("error")}")
        return RestoreState.Failed(out.optString("message", out.getString("error")))
    }

    /** Runs [body] on a new thread and posts its state; anything it throws becomes [RestoreState.Failed]. */
    private fun worker(name: String, body: () -> RestoreState) {
        thread(name = name) {
            val next = try {
                body()
            } catch (e: Throwable) {
                Log.e(Restore.TAG, "$name: $e")
                RestoreState.Failed("Something went wrong ($e).")
            }
            _state.postValue(next)
        }
    }

    private fun describe(o: JSONObject): String {
        val dbs = o.getJSONArray("databases").let { a -> (0 until a.length()).map { a.getString(it) } }
        val grants = o.getJSONArray("grants").let { a ->
            (0 until a.length()).map { a.getJSONObject(it) }
                .map { "  ${it.getString("mode")} ${it.getString("capability")} on ${it.getString("target")}" }
        }
        val extensions = o.optJSONArray("extensions").let { a ->
            (0 until (a?.length() ?: 0)).map { a!!.getJSONObject(it) }.map {
                RestoredExtension(it.getString("name"), it.getString("version"), it.getBoolean("active"))
            }
        }
        return buildString {
            appendLine("Restore replaces all of PiDroid's data with this backup's:")
            appendLine("Databases: ${dbs.joinToString()}")
            appendLine("Files: ${o.getLong("files")}")
            appendLine("Permissions restored (always): ${if (grants.isEmpty()) "none" else ""}")
            grants.forEach { appendLine(it) }
            extensionLines(extensions).forEach { appendLine(it) }
        }
    }
}

/** One installed extension version a backup brings back (`inspectArchive`'s `extensions`; Rust checked each). */
internal data class RestoredExtension(val name: String, val version: String, val active: Boolean)

/**
 * The confirmation's extension lines (plan 2a ruling M4): every version the restore brings back, with whether it is
 * on, so the user sees extension code coming back before "Replace all data".
 */
internal fun extensionLines(extensions: List<RestoredExtension>): List<String> =
    if (extensions.isEmpty()) {
        listOf("Extensions restored: none")
    } else {
        listOf("Extensions restored (their code runs again if on):") +
            extensions.map { "  ${it.name} ${it.version} (${if (it.active) "on" else "off"})" }
    }

/**
 * Asks for the archive's passphrase, shows what a restore would bring back
 * (`Native.inspectArchive`: the databases, the file count, the `always` grants and the installed
 * extension versions) in a trusted frame ("PiDroid asks", lock badge, accent border) around the
 * summary and "Replace all data",
 * which runs `Native.restore` with the inspected passphrase and digest (a changed archive is
 * refused), deletes the archive copy, relaunches [MainActivity] and exits. "Cancel" (and Back)
 * deletes the copy and goes back too. While a check or a restore runs, every button is
 * disabled and Back does nothing. The state lives in [RestoreViewModel]: a recreate re-renders
 * it and starts nothing.
 */
class RestoreActivity : ComponentActivity() {
    private val vm: RestoreViewModel by viewModels()
    private lateinit var archive: File
    private lateinit var pass: EditText
    private lateinit var summary: TextView
    private lateinit var check: Button
    private lateinit var replace: Button
    private lateinit var cancel: Button

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        archive = File(intent.getStringExtra(Restore.EXTRA_ARCHIVE) ?: run { finish(); return })
        val dp = resources.displayMetrics.density
        pass = EditText(this).apply {
            hint = "Backup passphrase"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            isSaveEnabled = false
        }
        summary = TextView(this).apply { setTextIsSelectable(true) }
        check = Button(this).apply {
            text = "Check backup"
            setOnClickListener { vm.inspect(archive, pass.text.toString()) }
        }
        replace = Button(this).apply {
            text = "Replace all data"
            setOnClickListener { vm.restore(dataDir(), archive) }
        }
        cancel = Button(this).apply {
            text = "Cancel"
            setOnClickListener { leave() }
        }
        val pad = (16 * dp).toInt()
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            addView(TextView(context).apply {
                text = "Restore replaces all of PiDroid's data with the backup's. The provider key and other secrets stay as they are."
            })
            listOf(pass, check).forEach { addView(it) }
            addView(trustedFrame(dp, summary, replace), LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply { topMargin = pad / 2; bottomMargin = pad / 2 })
            addView(cancel)
        })
        // Back is Cancel while idle; while a check or a restore runs (Cancel disabled) it is
        // swallowed, so the activity is never finished under a running restore.
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (cancel.isEnabled) leave()
            }
        })
        // Nothing runs in this VM yet: an earlier process may have left inspect staging behind.
        if (vm.state.value == RestoreState.Idle) clearInspectLeftovers()
        vm.state.observe(this, ::render)
        // Only on the first create: a recreate must not start a second inspect and restore.
        if (savedInstanceState == null) {
            DebugHooks.restorePassphrase(intent)?.let {
                vm.auto = true
                vm.inspect(archive, it)
            }
        }
    }

    private fun render(s: RestoreState) {
        val busy = s is RestoreState.Checking || s is RestoreState.Restoring || s is RestoreState.Done
        check.isEnabled = !busy
        cancel.isEnabled = !busy
        pass.isEnabled = !busy
        replace.isEnabled = s is RestoreState.Checked
        summary.text = when (s) {
            RestoreState.Idle -> "Check the backup to see what it restores."
            RestoreState.Checking -> "Checking…"
            is RestoreState.Checked -> s.summary
            RestoreState.Restoring, RestoreState.Done -> "Restoring…"
            is RestoreState.Failed -> "Cannot restore: ${s.message}"
        }
        if (vm.auto) auto(s)
        if (s == RestoreState.Done) leave()
    }

    /** Debug build only: the self-test confirms the inspected archive at once and logs the end. */
    private fun auto(s: RestoreState) {
        when (s) {
            is RestoreState.Checked -> vm.restore(dataDir(), archive)
            is RestoreState.Failed -> {
                DebugHooks.restoreFinished("failed: ${s.message}")
                leave()
            }
            RestoreState.Done -> DebugHooks.restoreFinished("restored")
            else -> {}
        }
    }

    /**
     * The trusted frame around [content]: a 2 dp border in the theme's accent color, a lock
     * badge and the title "PiDroid asks" (spec §7.3; the Inbox's `TrustedFrame` equivalent).
     */
    private fun trustedFrame(dp: Float, vararg content: android.view.View): LinearLayout {
        val accent = theme.obtainStyledAttributes(intArrayOf(android.R.attr.colorAccent)).run {
            // An opaque fallback (Material teal) if the theme has no accent: never invisible.
            try { getColor(0, ACCENT_FALLBACK) } finally { recycle() }
        }
        val pad = (12 * dp).toInt()
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            background = GradientDrawable().apply {
                setStroke((2 * dp).toInt().coerceAtLeast(1), accent)
                cornerRadius = 8 * dp
            }
            addView(LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                addView(ImageView(context).apply {
                    setImageResource(android.R.drawable.ic_lock_lock)
                    setColorFilter(accent)
                    contentDescription = null // the title says it
                }, LinearLayout.LayoutParams((24 * dp).toInt(), (24 * dp).toInt()).apply {
                    marginEnd = (8 * dp).toInt()
                })
                addView(TextView(context).apply {
                    text = "PiDroid asks"
                    setTypeface(typeface, Typeface.BOLD)
                    setTextColor(accent)
                })
            })
            content.forEach { addView(it) }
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

    private companion object {
        /** The trusted frame's border when the theme gives no `colorAccent` (opaque). */
        const val ACCENT_FALLBACK = 0xFF009688.toInt()
    }
}
