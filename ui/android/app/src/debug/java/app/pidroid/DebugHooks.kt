package app.pidroid

import android.app.Activity
import android.app.Application
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Process
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.util.Log
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.io.FileInputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.security.MessageDigest
import org.json.JSONObject
import app.pidroid.convert.ConvertNative
import app.pidroid.debug.CalendarSeeder
import app.pidroid.debug.DebugNative
import app.pidroid.debug.MockProvider
import app.pidroid.debug.RuntimeEvidence
import app.pidroid.debug.SelfTest
import app.pidroid.restore.Restore
import app.pidroid.runtime.IRuntime
import java.io.IOException
import kotlin.concurrent.thread

/** Debug-build hooks around the core's init. */
object DebugHooks {
    /**
     * `HostChannel.openSignIn` also opens loopback `http://127.0.0.1:<port>` sign-in pages: the
     * in-app mock's (W9, FT#15; it replaced a `FLAG_DEBUGGABLE` check).
     */
    const val signInTestHosts: Boolean = true

    /** The in-app mock provider, once [beforeInit] started it. */
    @Volatile
    var mock: MockProvider? = null
        private set

    /** Why the in-app mock is not running, or null when it is. */
    @Volatile
    var mockError: String? = null
        private set

    /**
     * Starts the in-app mock provider (Rust, in the core: [MockProvider]) and returns its origin,
     * so the debug build never talks to the real API: its turns are answered with the
     * `anthropic_hello.sse` fixture's text (and the scripted turns of the mock's markers). If the
     * mock cannot start (its port is taken), the origin is returned anyway, so the core still never
     * reaches the real API; turns then fail, and [mockError] says why.
     */
    fun beforeInit(app: Application): String? {
        mock?.let { return it.origin }
        return try {
            val server = MockProvider.start().also { mock = it }
            mockError = null
            Log.i("Pidroid", "debug: mock provider at ${server.origin}")
            if (SelfTest.stallOnResume(app)) server.armStall()
            server.origin
        } catch (e: IOException) {
            mockError = "mock provider did not start on 127.0.0.1:${MockProvider.PORT}: ${e.message}"
            Log.e("Pidroid", "debug: $mockError")
            "http://127.0.0.1:${MockProvider.PORT}"
        }
    }

    /** Where [githubMockOrigin]'s port is kept, set by `pidroid-debug://github-mock` ([SelfTestActivity]). */
    const val PREFS = "debug"
    const val GITHUB_MOCK_PORT = "githubMockPort"

    /**
     * `Core.init`: the loopback origin standing in for github.com, or null for the real one. A
     * change applies from the next process start. Honoured on an emulator only: any app on the
     * device can set the port and listen on it, and would receive the saved GitHub token.
     */
    fun githubMockOrigin(context: Context): String? {
        if (Build.HARDWARE != "ranchu") return null
        val port = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getInt(GITHUB_MOCK_PORT, 0)
        return if (port in 1..65535) "http://127.0.0.1:$port" else null
    }

    /** After init: resumes a self-test that ended its process (`filesDir/selftest/pending.json`). */
    fun afterInit(app: Application) {
        SelfTest.resumePending(app)
    }

    /** `MainActivity`: `pidroid-debug://recreate` recreates the activity (a new Flutter engine). */
    fun isRecreateLink(intent: Intent): Boolean =
        intent.action == Intent.ACTION_VIEW && intent.data?.scheme == "pidroid-debug" && intent.data?.host == "recreate"

    /** `RestoreActivity`: the self-test's passphrase (extra `debugPassphrase`), confirmed at once. */
    fun restorePassphrase(intent: Intent): String? = intent.getStringExtra(Restore.EXTRA_DEBUG_PASSPHRASE)

    /** `RestoreActivity` (the `:restore` process): the self-test log gets the result. */
    fun restoreFinished(result: String) {
        Log.i("PidroidTest", "INFO restore: $result")
    }

    /**
     * `MainActivity`: the UI journeys' test channel `app.pidroid.debug/test` (debug build only).
     * `copyAsset {asset, path}` copies a debug asset (a test photo) to `path`, which must be in
     * the app's files or cache directory, for a journey to pick it in a system picker;
     * `download {name, asset | text}` saves one in the shared Downloads (MediaStore);
     * `githubMockPort` returns the mock GitHub's port, 0 for none ([githubMockOrigin]); `debugCall {op, args}` runs a core debug op ([DebugNative.debugCall], `args` its JSON) off
     * the main thread and returns its JSON; `seedCalendar` writes the test calendars
     * ([CalendarSeeder.seed]) and returns their ids as JSON text.
     */
    fun configureEngine(activity: Activity, messenger: BinaryMessenger) {
        val app = activity.applicationContext
        MethodChannel(messenger, "app.pidroid.debug/test").setMethodCallHandler { call, result ->
            when (call.method) {
                "copyAsset" -> {
                    val asset = call.argument<String>("asset")
                    val path = call.argument<String>("path")
                    val target = path?.let { File(it).canonicalFile }
                    val roots = listOf(app.filesDir, app.cacheDir).map { it.canonicalPath + "/" }
                    if (asset == null || target == null || roots.none { target.path.startsWith(it) }) {
                        result.error("invalid", "copyAsset needs an asset and a path in filesDir or cacheDir", null)
                    } else {
                        try {
                            target.parentFile?.mkdirs()
                            app.assets.open(asset).use { input -> target.outputStream().use { input.copyTo(it) } }
                            result.success(target.length())
                        } catch (e: IOException) {
                            result.error("failed", e.toString(), null)
                        }
                    }
                }
                "download" -> {
                    // A file in the shared Downloads collection (MediaStore), as if downloaded:
                    // the attachment journey picks it in the document picker (the app's own
                    // providers are refused there, F2).
                    val name = call.argument<String>("name")
                    val asset = call.argument<String>("asset")
                    val text = call.argument<String>("text")
                    // Binary content a test built (J29's skill archive).
                    val base64 = call.argument<String>("base64")
                    try {
                        val bytes = asset?.let { app.assets.open(it).use { s -> s.readBytes() } }
                            ?: text?.toByteArray()
                            ?: base64?.let { android.util.Base64.decode(it, android.util.Base64.DEFAULT) }
                        requireNotNull(name); requireNotNull(bytes)
                        val values = android.content.ContentValues().apply {
                            put(android.provider.MediaStore.Downloads.DISPLAY_NAME, name)
                        }
                        val uri = app.contentResolver.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                            ?: throw IOException("MediaStore refused $name")
                        app.contentResolver.openOutputStream(uri)!!.use { it.write(bytes) }
                        result.success(uri.toString())
                    } catch (e: Exception) {
                        result.error("failed", e.toString(), null)
                    }
                }
                "githubMockPort" ->
                    result.success(
                        app.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getInt(GITHUB_MOCK_PORT, 0),
                    )
                "debugCall" -> {
                    val op = call.argument<String>("op")
                    val args = call.argument<String>("args")
                    if (op == null || args == null) {
                        result.error("invalid", "debugCall needs an op and its JSON args", null)
                    } else {
                        thread(name = "debug-call") {
                            val out = DebugNative.debugCall(op, args)
                            activity.runOnUiThread { result.success(out) }
                        }
                    }
                }
                "seedCalendar" -> {
                    // Phase 6b P20: the test calendars (CalendarSeeder), off the main thread;
                    // `{"work","personal","hidden","standup"}` ids as a JSON string.
                    thread(name = "seed-calendar") {
                        val out = try {
                            Result.success(CalendarSeeder.seed(app).toString())
                        } catch (e: Exception) {
                            Result.failure(e)
                        }
                        activity.runOnUiThread {
                            out.fold({ result.success(it) }, { result.error("failed", it.toString(), null) })
                        }
                    }
                }
                else -> result.notImplemented()
            }
        }
    }

    /**
     * The extra of a self-test's bind of `CodemodeService` (`codemode_child_isolated`, suite
     * `core`): a file in the app's data that the service's process tries to open.
     */
    const val CODEMODE_ISOLATION_EXTRA = "app.pidroid.debug.codemodeIsolation"

    /**
     * `CodemodeService.onBind`, in the codemode child's own process: for a bind carrying
     * [CODEMODE_ISOLATION_EXTRA], what the process can reach, as JSON `{uid, pid, isolated, net,
     * data}`: its UID and pid, `Process.isIsolated()`, the outcome of a TCP connect to the in-app
     * mock on 127.0.0.1 (`connected`, or `refused: <exception>`) and of opening the extra's file
     * (`opened`, or `refused: <exception>`). The service then serves this text instead of a
     * script. Null for any other bind.
     */
    fun codemodeIsolationReport(intent: Intent): String? {
        val dataFile = intent.getStringExtra(CODEMODE_ISOLATION_EXTRA) ?: return null
        val net = try {
            Socket().use { it.connect(InetSocketAddress("127.0.0.1", MockProvider.PORT), 2_000) }
            "connected"
        } catch (e: Exception) {
            "refused: $e"
        }
        val data = try {
            FileInputStream(dataFile).use { it.read() }
            "opened"
        } catch (e: Exception) {
            "refused: $e"
        }
        return JSONObject()
            .put("uid", Process.myUid())
            .put("pid", Process.myPid())
            .put("isolated", Process.isIsolated())
            .put("net", net)
            .put("data", data)
            .toString()
    }

    /**
     * The extra of a self-test's bind of `RuntimeService` (`runtime_child_isolated`, suite
     * `core`): the app's data dir, which the service's process tries to open.
     */
    const val RUNTIME_ISOLATION_EXTRA = "app.pidroid.debug.runtimeIsolation"

    /**
     * `RuntimeService.onBind`, in the runtime child's own process (Phase 4 Task 7, preflight F9):
     * for a bind carrying [RUNTIME_ISOLATION_EXTRA], what the process can reach, as JSON `{uid,
     * pid, isolated, data}`: its UID and pid, `Process.isIsolated()` and the outcome of
     * `open(2)` on the extra's directory (`opened`, or the errno's name, such as `EACCES`). The
     * service then writes this text to its `serve` output instead of serving. Null for any other
     * bind.
     */
    fun runtimeIsolationReport(intent: Intent): String? {
        val dataDir = intent.getStringExtra(RUNTIME_ISOLATION_EXTRA) ?: return null
        val data = try {
            Os.close(Os.open(dataDir, OsConstants.O_RDONLY, 0))
            "opened"
        } catch (e: ErrnoException) {
            OsConstants.errnoName(e.errno) ?: "errno ${e.errno}"
        } catch (e: Exception) {
            "refused: $e"
        }
        return JSONObject()
            .put("uid", Process.myUid())
            .put("pid", Process.myPid())
            .put("isolated", Process.isIsolated())
            .put("data", data)
            .toString()
    }

    /** The start of an input that makes the isolated converter die part way (suite `html`). */
    const val HTML_CRASH_MARKER = "<!--pidroid-selftest-crash-mid-call-->"

    /**
     * ConvertService: whether [input] asks it to die part way through its output (it writes a few
     * bytes, then kills its process), so a self-test can check the client reports a crash.
     */
    fun convertCrashMidCall(input: ByteArray): Boolean =
        input.size >= HTML_CRASH_MARKER.length &&
            String(input, 0, HTML_CRASH_MARKER.length, Charsets.ISO_8859_1) == HTML_CRASH_MARKER

    /**
     * Set by a measurement (suite `packagesperf`): the memory cap the next streamed conversions
     * put on their own process, `ConvertNative.limitMemory`'s kind and headroom in bytes.
     */
    @Volatile
    var convertMemoryLimit: Pair<Int, Long>? = null

    private const val CONVERT_LIMIT_KIND = "app.pidroid.debug.convertLimitKind"
    private const val CONVERT_LIMIT_BYTES = "app.pidroid.debug.convertLimitBytes"
    private const val CONVERT_SAMPLE = "app.pidroid.debug.convertSample"

    /** `ConvertClient.stream`: what the bind tells the converter's process to do. */
    fun convertStreamIntent(intent: Intent) {
        intent.putExtra(CONVERT_SAMPLE, true)
        convertMemoryLimit?.let { (kind, bytes) ->
            intent.putExtra(CONVERT_LIMIT_KIND, kind).putExtra(CONVERT_LIMIT_BYTES, bytes)
        }
    }

    /**
     * `ConvertService.onBind`, in the converter's process: puts the asked memory cap on it, and
     * logs its memory every half second, so that what a killed process had reached is known.
     */
    fun convertServiceBound(intent: Intent) {
        if (intent.hasExtra(CONVERT_LIMIT_KIND)) {
            val set = ConvertNative.limitMemory(
                intent.getIntExtra(CONVERT_LIMIT_KIND, 0),
                intent.getLongExtra(CONVERT_LIMIT_BYTES, 0),
            )
            Log.i("PidroidConvert", "debug: memory limit: $set")
        }
        if (intent.getBooleanExtra(CONVERT_SAMPLE, false)) {
            thread(name = "convert-sample", isDaemon = true) {
                while (true) {
                    val memory = File("/proc/self/status").readLines()
                        .filter { it.startsWith("Vm") && it.substringBefore(':') in setOf("VmSize", "VmData", "VmRSS", "VmHWM", "VmSwap") }
                        .joinToString(" ") { it.replace(Regex("\\s+"), " ") }
                    Log.i("PidroidConvert", "debug: pid ${Process.myPid()} $memory")
                    Thread.sleep(500)
                }
            }
        }
    }

    /** `RuntimeClient.spawn`: the self-tests' kill evidence keeps the child ([RuntimeEvidence]). */
    fun runtimeSpawned(handle: Int, kind: Int, pid: Int, service: IRuntime) =
        RuntimeEvidence.spawned(handle, kind, pid, service)

    /** `RuntimeClient.kill`: the killed child's binder is kept as evidence ([RuntimeEvidence]). */
    fun runtimeKilled(handle: Int) = RuntimeEvidence.killed(handle)

    /** `HostBridge.runtimeMemory`: the perf record's `[child, main]` PSS ([RuntimeEvidence.memory]). */
    fun runtimeMemory(): LongArray? = RuntimeEvidence.memory()

    /**
     * `Core.init`: the SHA-256 of this APK's own signing certificate, as lowercase hex (Decision
     * 7). Rust's test-hooks build adds it to the Anytype pins, so the in-APK fake bridge, signed
     * alike, is trusted. Null when it cannot be read or the APK has more than one signer.
     */
    fun anytypeTestPin(context: Context): String? = try {
        val info = context.packageManager.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
        val signers = info.signingInfo?.apkContentsSigners
        if (signers == null || signers.size != 1) {
            null
        } else {
            MessageDigest.getInstance("SHA-256").digest(signers[0].toByteArray())
                .joinToString("") { "%02x".format(it) }
        }
    } catch (e: Exception) {
        Log.w("Pidroid", "debug: no Anytype test pin: $e")
        null
    }
}
