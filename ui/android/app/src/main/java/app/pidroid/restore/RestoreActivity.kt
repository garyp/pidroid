package app.pidroid.restore

import android.content.Context
import android.content.Intent
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.os.Process
import android.text.InputType
import android.util.Log
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.ImageView
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.LiveData
import androidx.lifecycle.MutableLiveData
import androidx.lifecycle.ViewModel
import app.pidroid.DebugHooks
import app.pidroid.MainActivity
import app.pidroid.core.Core
import app.pidroid.core.Native
import com.google.android.material.appbar.MaterialToolbar
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.color.MaterialColors
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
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
                .map { "  ${it.getString("mode")} ${it.getString("sentence")} (${it.getString("verb")} ${it.getString("path")})" }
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
class RestoreActivity : AppCompatActivity() {
    private val vm: RestoreViewModel by viewModels()
    private lateinit var archive: File
    private lateinit var pass: EditText
    private lateinit var summary: TextView
    private lateinit var check: Button
    private lateinit var replace: Button
    private lateinit var cancel: Button

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        archive = File(intent.getStringExtra(Restore.EXTRA_ARCHIVE) ?: run { finish(); return })
        val field = TextInputLayout(this, null, com.google.android.material.R.attr.textInputOutlinedStyle).apply {
            hint = "Backup passphrase"
        }
        pass = TextInputEditText(field.context).apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            isSaveEnabled = false
            // A password input type switches to monospace, which the hint would take over.
            typeface = Typeface.DEFAULT
        }
        field.addView(pass)
        // Set after the field is in: the toggle reads the input type.
        field.endIconMode = TextInputLayout.END_ICON_PASSWORD_TOGGLE
        summary = TextView(this).apply {
            setTextIsSelectable(true)
            setTextAppearance(com.google.android.material.R.style.TextAppearance_Material3_BodyMedium)
        }
        check = MaterialButton(this, null, com.google.android.material.R.attr.materialButtonTonalStyle).apply {
            text = "Check backup"
            setOnClickListener { vm.inspect(archive, pass.text.toString()) }
        }
        replace = MaterialButton(this).apply {
            text = "Replace all data"
            setOnClickListener { vm.restore(dataDir(), archive) }
        }
        cancel = MaterialButton(this, null, com.google.android.material.R.attr.materialButtonOutlinedStyle).apply {
            text = "Cancel"
            setOnClickListener { leave() }
        }
        setContentView(screen(field))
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
     * The screen, laid out like the app's own pages: a title bar over a scrolling column. It draws edge to edge, so
     * it pads itself clear of the system bars and the keyboard; the column then scrolls the focused field into view
     * (developer.android.com, "Set up window insets").
     */
    private fun screen(field: View): View {
        val gap = dp(16)
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(gap, gap, gap, gap)
            addView(TextView(context).apply {
                text = "Restore replaces all of PiDroid's data with the backup's. The provider key and other " +
                    "secrets stay as they are."
                setTextAppearance(com.google.android.material.R.style.TextAppearance_Material3_BodyMedium)
            })
            addView(field, below(gap))
            addView(check, below(dp(8), LinearLayout.LayoutParams.WRAP_CONTENT))
            addView(trustedFrame(summary, replace), below(gap))
            addView(cancel, below(gap, LinearLayout.LayoutParams.WRAP_CONTENT))
        }
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            addView(MaterialToolbar(context).apply { title = "Restore a backup" })
            addView(ScrollView(context).apply { addView(column) }, LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
            ))
        }
        ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
            val clear = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or
                    WindowInsetsCompat.Type.ime(),
            )
            view.setPadding(clear.left, clear.top, clear.right, clear.bottom)
            WindowInsetsCompat.CONSUMED
        }
        return root
    }

    private fun dp(n: Int) = (n * resources.displayMetrics.density).toInt()

    private fun below(margin: Int, width: Int = LinearLayout.LayoutParams.MATCH_PARENT) =
        LinearLayout.LayoutParams(width, LinearLayout.LayoutParams.WRAP_CONTENT).apply { topMargin = margin }

    /**
     * The trusted frame around [content], as the app draws it (spec §7.3; `TrustedFrame` in
     * `ui/lib/trusted/trusted_frame.dart`): a 2 dp border in the theme's tertiary color, a lock badge over the
     * border's top-left edge and the title "PiDroid asks".
     */
    private fun trustedFrame(vararg content: View): View {
        val tertiary = MaterialColors.getColor(this, com.google.android.material.R.attr.colorTertiary, TAG_COLORS)
        val onTertiary = MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnTertiary, TAG_COLORS)
        val badge = dp(24)
        val card = MaterialCardView(this, null, com.google.android.material.R.attr.materialCardViewOutlinedStyle)
        card.strokeColor = tertiary
        card.strokeWidth = dp(2)
        card.radius = dp(12).toFloat()
        card.addView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(20), dp(16), dp(16))
            addView(TextView(context).apply {
                text = "PiDroid asks"
                setTextAppearance(com.google.android.material.R.style.TextAppearance_Material3_TitleMedium)
            })
            content.forEach { addView(it, below(dp(8))) }
        })
        return FrameLayout(this).apply {
            addView(card, FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT,
            ).apply { topMargin = badge / 2 })
            addView(ImageView(context).apply {
                setImageResource(android.R.drawable.ic_lock_lock)
                setColorFilter(onTertiary)
                setPadding(dp(5), dp(5), dp(5), dp(5))
                background = GradientDrawable().apply {
                    shape = GradientDrawable.OVAL
                    setColor(tertiary)
                }
                contentDescription = "PiDroid"
                elevation = dp(2).toFloat()
            }, FrameLayout.LayoutParams(badge, badge).apply { marginStart = dp(12) })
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
        /** Names this screen in the error if the theme lacks a color. */
        const val TAG_COLORS = "RestoreActivity"
    }
}
