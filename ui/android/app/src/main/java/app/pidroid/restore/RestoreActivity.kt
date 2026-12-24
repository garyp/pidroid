package app.pidroid.restore

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Process
import android.util.Log
import android.view.View
import androidx.activity.OnBackPressedCallback
import androidx.activity.viewModels
import androidx.lifecycle.LiveData
import androidx.lifecycle.MutableLiveData
import androidx.lifecycle.ViewModel
import androidx.lifecycle.lifecycleScope
import app.pidroid.DebugHooks
import app.pidroid.MainActivity
import app.pidroid.RestoreFlutterApi
import app.pidroid.RestoreHostApi
import app.pidroid.RestoreView
import app.pidroid.core.Core
import app.pidroid.core.HostBridge
import app.pidroid.core.Native
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import kotlinx.coroutines.launch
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

private const val ALL_PARTS =
    """["conversations","files","extensions","skills","settings","permissions","keys"]"""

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
    fun restore(host: HostBridge, dataDir: File, archive: File) {
        val checked = _state.value as? RestoreState.Checked ?: return
        _state.value = RestoreState.Restoring
        worker("restore") {
            val out = JSONObject(Native.restore(host, dataDir.path, archive.path, checked.passphrase, checked.digest, ALL_PARTS))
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
            val keys = o.optJSONArray("keys")
            keyLines((0 until (keys?.length() ?: 0)).map { keys!!.getString(it) }).forEach { appendLine(it) }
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

/** The confirmation's key lines: the names of the keys the backup holds, never a value. */
internal fun keyLines(names: List<String>): List<String> =
    if (names.isEmpty()) {
        listOf("Keys in this backup: none")
    } else {
        listOf("Keys in this backup (keys already on this device are kept):") + names.map { "  $it" }
    }

/**
 * Hosts the restore screen (`RestoreScreen` in `ui/lib/restore/restore_screen.dart`, entry point
 * `restoreMain`), which asks for the archive's passphrase, shows what a restore would bring back
 * (`Native.inspectArchive`: the databases, the file count, the `always` grants and the installed
 * extension versions) and confirms it. [replace] runs `Native.restore` with the inspected
 * passphrase and digest (a changed archive is refused), then deletes the archive copy, relaunches
 * [MainActivity] and exits; [cancel] deletes the copy and goes back too. The state lives in
 * [RestoreViewModel]: a recreate shows it again and starts nothing.
 */
class RestoreActivity : FlutterFragmentActivity(), RestoreHostApi {
    private val vm: RestoreViewModel by viewModels()
    private val archive by lazy { File(intent.getStringExtra(Restore.EXTRA_ARCHIVE).orEmpty()) }
    private var screen: RestoreFlutterApi? = null

    override fun getDartEntrypointFunctionName() = "restoreMain"

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!intent.hasExtra(Restore.EXTRA_ARCHIVE)) {
            finish()
            return
        }
        // A trusted confirmation (spec §7.3): other apps' overlays are hidden, and a touch that
        // passed through another app's window is dropped, as on the app's trusted cards.
        window.setHideOverlayWindows(true)
        findViewById<View>(android.R.id.content).filterTouchesWhenObscured = true
        // Back before Flutter is up; after that the screen's own handler takes it.
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = cancel()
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

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val messenger = flutterEngine.dartExecutor.binaryMessenger
        RestoreHostApi.setUp(messenger, this)
        screen = RestoreFlutterApi(messenger)
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        screen = null
        RestoreHostApi.setUp(flutterEngine.dartExecutor.binaryMessenger, null)
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun current() = view(vm.state.value ?: RestoreState.Idle)

    override fun check(passphrase: String) = vm.inspect(archive, passphrase)

    override fun replace() = vm.restore(HostBridge(application), dataDir(), archive)

    override fun cancel() {
        if (!current().busy) leave()
    }

    private fun render(s: RestoreState) {
        // Dropped if the engine is gone: the next screen asks with [current].
        screen?.let { to -> lifecycleScope.launch { runCatching { to.show(view(s)) } } }
        if (vm.auto) auto(s)
        if (s == RestoreState.Done) leave()
    }

    private fun view(s: RestoreState) = RestoreView(
        message = when (s) {
            RestoreState.Idle -> "Check the backup to see what it restores."
            RestoreState.Checking -> "Checking…"
            is RestoreState.Checked -> s.summary
            RestoreState.Restoring, RestoreState.Done -> "Restoring…"
            is RestoreState.Failed -> "Cannot restore: ${s.message}"
        },
        busy = s is RestoreState.Checking || s is RestoreState.Restoring || s is RestoreState.Done,
        canReplace = s is RestoreState.Checked,
    )

    /** Debug build only: the self-test confirms the inspected archive at once and logs the end. */
    private fun auto(s: RestoreState) {
        when (s) {
            is RestoreState.Checked -> vm.restore(HostBridge(application), dataDir(), archive)
            is RestoreState.Failed -> {
                DebugHooks.restoreFinished("failed: ${s.message}")
                leave()
            }
            RestoreState.Done -> DebugHooks.restoreFinished("restored")
            else -> {}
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
}
