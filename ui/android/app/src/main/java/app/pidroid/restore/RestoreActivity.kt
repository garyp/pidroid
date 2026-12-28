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
import app.pidroid.RestorePart
import app.pidroid.RestoreView
import app.pidroid.core.Core
import app.pidroid.core.HostBridge
import app.pidroid.core.Native
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import kotlinx.coroutines.launch
import org.json.JSONArray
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
     * The archive was inspected: [parts] is what it holds, [ticked] the ids of those the user
     * takes, [digest] the archive's SHA-256 the user is shown them for, [passphrase] the one it
     * was inspected with. "Replace ticked parts" restores with all three. Not a data class:
     * `toString` must not print the passphrase.
     */
    class Checked(
        val parts: List<PartLine>,
        val ticked: Set<String>,
        val digest: String,
        val passphrase: String,
    ) : RestoreState {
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
            else {
                val parts = partLines(contents(out))
                RestoreState.Checked(parts, parts.map { it.id }.toSet(), out.getString("digest"), passphrase)
            }
        }
    }

    /** Ticks or unticks the part [id] of the [RestoreState.Checked] archive. */
    fun setPart(id: String, ticked: Boolean) {
        val c = _state.value as? RestoreState.Checked ?: return
        val now = if (ticked) c.ticked + id else c.ticked - id
        _state.value = RestoreState.Checked(c.parts, now, c.digest, c.passphrase)
    }

    /** Restores the ticked parts of the [RestoreState.Checked] archive with its passphrase and digest. */
    fun restore(host: HostBridge, dataDir: File, archive: File) {
        val checked = _state.value as? RestoreState.Checked ?: return
        if (checked.ticked.isEmpty()) return
        val parts = JSONArray(checked.parts.map { it.id }.filter { it in checked.ticked }).toString()
        _state.value = RestoreState.Restoring
        worker("restore") {
            val out = JSONObject(Native.restore(host, dataDir.path, archive.path, checked.passphrase, checked.digest, parts))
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

    /** `inspectArchive`'s answer [o] as [BackupContents]. */
    private fun contents(o: JSONObject): BackupContents {
        fun strings(name: String) = o.optJSONArray(name).let { a -> (0 until (a?.length() ?: 0)).map { a!!.getString(it) } }
        fun objects(name: String) = o.optJSONArray(name).let { a -> (0 until (a?.length() ?: 0)).map { a!!.getJSONObject(it) } }
        fun count(of: JSONObject, name: String) = if (of.isNull(name)) null else of.getLong(name)
        return BackupContents(
            conversations = o.getBoolean("conversations"),
            attachments = o.getLong("files") - o.getLong("userFiles"),
            files = o.getLong("userFiles"),
            extensions = objects("extensions").map {
                RestoredExtension(it.getString("name"), it.getString("version"), it.getBoolean("active"))
            },
            overlay = o.getBoolean("overlay"),
            skills = strings("skills"),
            instructions = o.getBoolean("instructions"),
            providers = o.getInt("providers"),
            mcpServers = o.getInt("mcpServers"),
            defaultModel = if (o.isNull("defaultModel")) null else o.getString("defaultModel"),
            limits = o.getJSONObject("limits").let {
                RestoredLimits(count(it, "dailyRequests"), count(it, "dailyBytes"))
            },
            permissions = objects("grants").map {
                "${it.getString("mode")} ${it.getString("sentence")} (${it.getString("verb")} ${it.getString("path")})"
            },
            keys = strings("keys"),
        )
    }
}

/** One installed extension version a backup brings back (`inspectArchive`'s `extensions`; Rust checked each). */
internal data class RestoredExtension(val name: String, val version: String, val active: Boolean)

internal data class RestoredLimits(val dailyRequests: Long?, val dailyBytes: Long?)

/** What a checked backup holds, as the screen describes it. */
internal data class BackupContents(
    val conversations: Boolean = false,
    val attachments: Long = 0,
    val files: Long = 0,
    val extensions: List<RestoredExtension> = emptyList(),
    val overlay: Boolean = false,
    val skills: List<String> = emptyList(),
    val instructions: Boolean = false,
    val providers: Int = 0,
    val mcpServers: Int = 0,
    val defaultModel: String? = null,
    val limits: RestoredLimits? = null,
    val permissions: List<String> = emptyList(),
    val keys: List<String> = emptyList(),
)

/** One part's line on the restore screen. */
data class PartLine(val id: String, val title: String, val detail: String)

/** [bytes] in MB (a MiB, as the Budgets page counts it) when it is a whole number of them. */
private fun size(bytes: Long) = if (bytes % (1L shl 20) == 0L) "${bytes shr 20} MB" else "$bytes bytes"

private fun many(n: Long, one: String) = if (n == 1L) "1 $one" else "$n ${one}s"

/**
 * The restore screen's parts, in order: every version of an extension with whether it is on,
 * the spending limits, and keys by name, never a value. A backup without keys has no line for
 * them.
 */
internal fun partLines(c: BackupContents): List<PartLine> {
    fun line(id: String, title: String, items: List<String>, between: String) =
        PartLine(id, title, items.joinToString(between).ifEmpty { "none in this backup" })
    val conversations = when {
        !c.conversations -> emptyList()
        c.attachments == 0L -> listOf("included")
        else -> listOf("included", many(c.attachments, "attachment"))
    }
    val extensions = c.extensions.map { "${it.name} ${it.version} (${if (it.active) "on" else "off"})" } +
        listOfNotNull("your changes to PiDroid".takeIf { c.overlay })
    val limits = c.limits?.let { l ->
        listOfNotNull(
            l.dailyRequests?.let { "daily limit $it requests" },
            l.dailyBytes?.let { "daily limit ${size(it)}" },
        ).ifEmpty { listOf("no daily limits") }
    }.orEmpty()
    val settings = listOfNotNull(
        "instructions".takeIf { c.instructions },
        c.providers.takeIf { it > 0 }?.let { many(it.toLong(), "provider") },
        c.mcpServers.takeIf { it > 0 }?.let { many(it.toLong(), "MCP server") },
        c.defaultModel?.let { "default model $it" },
    ) + limits
    val lines = listOf(
        line("conversations", "Conversations", conversations, ", "),
        line("files", "Files", listOfNotNull(c.files.takeIf { it > 0 }?.let { many(it, "file") }), ", "),
        line(
            "extensions",
            "Extensions",
            if (c.extensions.isEmpty()) extensions else extensions + "Their code runs again if on.",
            "\n",
        ),
        line("skills", "Skills", c.skills, ", "),
        line("settings", "Settings", settings, ", "),
        line("permissions", "Permissions", c.permissions, "\n"),
    )
    if (c.keys.isEmpty()) return lines
    return lines +
        PartLine("keys", "Keys", "${c.keys.joinToString()}\nKeys already on this device are kept.")
}

/**
 * [line]'s detail with [ticked] as the ticked parts. A restore of only one of Conversations and
 * Permissions removes permissions on an extension's own paths, which may name a conversation of
 * the other side, so the Permissions line says so then.
 */
internal fun shownDetail(line: PartLine, ticked: Set<String>): String =
    if (line.id == "permissions" && ("conversations" in ticked) != (line.id in ticked)) {
        "${line.detail}\nRestoring only one of Conversations and Permissions removes some " +
            "extension permissions. PiDroid will ask again when they are needed."
    } else {
        line.detail
    }

/**
 * Hosts the restore screen (`RestoreScreen` in `ui/lib/restore/restore_screen.dart`, entry point
 * `restoreMain`), which asks for the archive's passphrase, shows what a restore would bring back
 * (`Native.inspectArchive`, part by part) and confirms the parts the user ticks. [replace] runs
 * `Native.restore` with them and the inspected passphrase and digest (a changed archive is refused), then deletes the archive copy, relaunches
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

    override fun setPart(id: String, ticked: Boolean) = vm.setPart(id, ticked)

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
            is RestoreState.Checked -> ""
            RestoreState.Restoring, RestoreState.Done -> "Restoring…"
            is RestoreState.Failed -> "Cannot restore: ${s.message}"
        },
        busy = s is RestoreState.Checking || s is RestoreState.Restoring || s is RestoreState.Done,
        canReplace = s is RestoreState.Checked && s.ticked.isNotEmpty(),
        parts = (s as? RestoreState.Checked)?.let { c ->
            c.parts.map { RestorePart(it.id, it.title, shownDetail(it, c.ticked), it.id in c.ticked) }
        }.orEmpty(),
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
