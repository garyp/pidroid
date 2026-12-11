package app.pidroid.debug

import android.app.ActivityManager
import android.app.Application
import android.app.ApplicationStartInfo
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.provider.CalendarContract
import android.os.Process
import android.util.Base64
import android.os.SystemClock
import android.util.Log
import androidx.core.app.NotificationCompat
import app.pidroid.DebugHooks
import app.pidroid.MainActivity
import app.pidroid.ResumedActivity
import app.pidroid.codemode.CodemodeService
import app.pidroid.codemode.ICodemode
import app.pidroid.core.Core
import app.pidroid.core.Native
import app.pidroid.device.DeviceProvider
import app.pidroid.device.DeviceSources
import app.pidroid.device.calendar.CalendarSource
import app.pidroid.convert.ConvertClient
import app.pidroid.convert.ConvertNative
import app.pidroid.convert.ConvertReply
import app.pidroid.lifecycle.AgentService
import app.pidroid.signin.SignInService
import app.pidroid.lifecycle.PlatformReceiver
import app.pidroid.lifecycle.Waker
import app.pidroid.lifecycle.UserStop
import app.pidroid.notify.ApprovalNotifier
import app.pidroid.notify.ApprovalReceiver
import app.pidroid.notify.AwakeNotifier
import app.pidroid.notify.AwakeReceiver
import app.pidroid.restore.Restore
import app.pidroid.runtime.IRuntime
import app.pidroid.runtime.RuntimeClient
import app.pidroid.runtime.RuntimeService
import app.pidroid.shared.SafTrees
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.io.File
import java.util.zip.CRC32
import java.util.zip.Deflater
import java.util.zip.DeflaterOutputStream
import java.security.KeyStore
import java.security.MessageDigest
import java.util.TimeZone
import java.util.concurrent.CompletableFuture
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/**
 * Debug build only: the in-app self-tests, run on the emulator by
 * `scripts/emulator-selftest.sh <suite>` through `pidroid-debug://selftest/<suite>`.
 *
 * Logcat tag `PidroidTest`: `PASS <name> (<ms> ms)`, `FAIL <name>: <reason>`,
 * `SKIP <name>: <reason>`, `INFO <name>: <detail>`, and last
 * `SELFTEST DONE passed=<n> failed=<m> expected=<k>`, where `<k>` is the suite's test count
 * (the script fails unless passed + failed = expected, so a test lost across a resume shows).
 * Every test uses the dummy key `test-key` and the in-app mock provider; none uses a real key.
 */
object SelfTest {
    private const val TAG = "PidroidTest"
    /** `Notification.FLAG_SILENT` (`@hide`, API 36): the system's mark of a silent notification. */
    private const val FLAG_SILENT = 0x00020000
    /** The self-tests' own Keystore alias (Q1); the app's `pidroid-secrets-wrap-v1` is never touched. */
    private const val PROBE_ALIAS = "pidroid-selftest-wrap"
    /** The dummy provider key of every self-test; never a real key. */
    private const val TEST_KEY = "test-key"
    /**
     * The spec §4 recovery target after a kill (outside Doze), from the kill to the answer, is
     * 90 s with the release heartbeat (60 s). The debug APK's heartbeat is ~10 s (`jni/mod.rs`,
     * read through the `heartbeat` op), so its runs are held to a tighter bound; they no longer
     * time the release wait, which `waker.rs` pins in a unit test (journey audit Part 3).
     */
    private const val RECOVERY_MS = 40_000L

    /** The results so far of the run in progress. */
    private class Counts(var passed: Int = 0, var failed: Int = 0)

    /** [suite] is the run's suite (`all` or a name): a test that ends its process stores it. */
    private class Ctx(val context: Context, val suite: String, val counts: Counts = Counts()) {
        val scratch = File(context.cacheDir, "selftest")

        /** A fresh, empty scratch directory `name`. */
        fun freshDir(name: String): File = File(scratch, name).also {
            it.deleteRecursively()
            it.mkdirs()
        }

        fun asset(name: String): String = assetBytes(name).decodeToString()

        fun assetBytes(name: String): ByteArray = context.assets.open(name).use { it.readBytes() }
    }

    private val suites: Map<String, List<Pair<String, (Ctx) -> Unit>>> = mapOf(
        "core" to listOf(
            "keystore_roundtrip" to ::keystoreRoundtrip,
            "keystore_alias_missing" to ::keystoreAliasMissing,
            "sqlite_no_load_extension" to ::sqliteNoLoadExtension,
            "storage_conformance" to ::storageConformance,
            "env_conformance" to ::envConformance,
            "turn_against_mock" to ::turnAgainstMock,
            "resources_unpack" to ::resourcesUnpack,
            "ext_tests_in_sandbox" to ::extTestsInSandbox,
            // Codemode's isolated child processes (plan 2c Task 11).
            "codemode_child_isolated" to ::codemodeChildIsolated,
            "codemode_spin_responsive" to ::codemodeSpinResponsive,
            // The JS runtime's isolated process (Phase 4 Task 7).
            "runtime_child_isolated" to ::runtimeChildIsolated,
        ),
        // `all` runs suites in this order. A test that ends its process continues at the
        // next start (resumePending), which then runs the tests after it.
        "saf" to listOf(
            "saf_roundtrip" to ::safRoundtrip,
            "saf_read_grant_from_pick" to ::safReadGrantFromPick,
            "saf_duplicate_names" to ::safDuplicateNames,
            "saf_missing_document" to ::safMissingDocument,
        ),
        // Approval notifications (spec §7.3): unlock-required actions, the answer path into
        // the core, and foreground suppression.
        "notify" to listOf(
            "approval_actions_require_unlock" to ::approvalActionsRequireUnlock,
            "notification_answer_reaches_core" to ::notificationAnswerReachesCore,
            "shown_only_in_background" to ::shownOnlyInBackground,
            "summary_repost_is_silent" to ::summaryRepostIsSilent,
            "keep_going_resumes" to ::keepGoingResumes,
        ),
        // pidroid:device on Android (Task 9): the share chooser, agent notifications and their
        // PendingIntents. Nothing is launched.
        "device" to listOf(
            "share_builds_chooser" to ::shareBuildsChooser,
            "background_posts_notification" to ::backgroundPostsNotification,
            "notify_opens_conversation" to ::notifyOpensConversation,
            "distinct_pending_intents" to ::distinctPendingIntents,
            "open_builds_view_intent" to ::openBuildsViewIntent,
            "handlers_match_declarations" to ::handlersMatchDeclarations,
        ),
        // /device/calendar on Android (Phase 6b Task 8): CalendarSource over CalendarSeeder's
        // calendars, which every test seeds first. Needs READ_CALENDAR and WRITE_CALENDAR
        // (scripts/emulator-selftest.sh grants `calendar`).
        "calendar" to listOf(
            "provider_lists_calendars" to ::providerListsCalendars,
            "weekly_occurrences_carry_rule" to ::weeklyOccurrencesCarryRule,
            "exception_occurrence_resolves" to ::exceptionOccurrenceResolves,
            "all_day_dates_in_zones" to ::allDayDatesInZones,
            "outside_ids_never_returned" to ::outsideIdsNeverReturned,
            "limit_sets_truncated" to ::limitSetsTruncated,
            "search_finds_title" to ::searchFindsTitle,
            "event_detail_full" to ::eventDetailFull,
            "handler_output_validates" to ::handlerOutputValidates,
            "reply_cap_matches_declaration" to ::replyCapMatchesDeclaration,
        ),
        // web_fetch's HTML converter in the isolated ConvertService (Task 8b).
        "html" to listOf(
            "html_ordinary_page" to ::htmlOrdinaryPage,
            "html_hostile_times_out" to ::htmlHostileTimesOut,
            "html_crash_mid_call" to ::htmlCrashMidCall,
            "html_latency_and_size" to ::htmlLatencyAndSize,
            "transpile_in_converter" to ::transpileInConverter,
        ),
        // Image prepare in the isolated ConvertService (Task 11b): every image decode happens
        // there, except HEIF/AVIF, which the platform's media service decodes first
        // (MediaMetadataRetriever); hostile images are bounded and the app survives.
        "images" to listOf(
            "image_ordinary_photo" to ::imageOrdinaryPhoto,
            "image_hostile_bounded" to ::imageHostileBounded,
            "image_timeout_kills" to ::imageTimeoutKills,
            "convert_queue_busy" to ::convertQueueBusy,
            "image_heif_avif" to ::imageHeifAvif,
            "image_50mp_latency" to ::image50mpLatency,
        ),
        "restore" to listOf(
            // Ends the process: the restore runs in `:restore`, which relaunches the app.
            "export_inspect_restore" to ::exportInspectRestore,
        ),
        "lifecycle" to listOf(
            "active_turn_arms_heartbeat" to ::activeTurnArmsHeartbeat,
            "idle_stops_service" to ::idleStopsService,
            "signInService" to ::signInService,
            "clock_matches_platform" to ::clockMatchesPlatform,
            "boot_rearms_alarm" to ::bootRearmsAlarm,
            "alarm_without_core_disarms" to ::alarmWithoutCoreDisarms,
            // The isolated agent runtime's recovery from a killed child (Phase 4 Tasks 11, 12).
            "runtime_child_kill_mid_turn" to { ctx -> runtimeChildKill(ctx, midTurn = true) },
            "runtime_child_kill_idle" to { ctx -> runtimeChildKill(ctx, midTurn = false) },
            // It ends the process; the run's driver starts the next (plan 2c Task 11).
            "codemode_kill_replay" to ::codemodeKillReplay,
            // It ends the process; the next start finishes it (resumePending).
            "kill_resume_via_alarm" to ::killResumeViaAlarm,
            // Last: it needs the run's driver (scripts/emulator-selftest.sh) to stop the app.
            "user_stop_pauses" to ::userStopPauses,
        ),
        // A measurement, not part of `all`: real pages of up to 4 MiB fetched from the network
        // and converted in a fresh service each (Task 8b; the service logs its peak RSS).
        HTML_PERF to listOf("html_real_pages" to ::htmlRealPages),
        // A measurement, not part of `all`: 5 fresh-agent boots per mode (Task 11).
        // A probe, not part of `all` (report only): which other formats MediaMetadataRetriever
        // decodes, and PNG vs JPEG for the decoded HEIF pixels.
        MMR_PROBE to listOf("mmr_formats_probe" to ::mmrFormatsProbe),
        // A probe, not part of `all` (Phase 4 Task 1, M5): whether the isolated runtime child,
        // bound without BIND_NOT_PERCEPTIBLE, keeps the foreground AgentService's importance.
        SPLIT_PROBE to listOf("runtime_child_importance" to ::runtimeChildImportance),
        // Not part of `all` (Phase 4 Task 11, M5): `lifecycle`'s two kill tests on their own (Task
        // 12 moved them into `lifecycle`), for a quick run.
        SPLIT_LIFECYCLE to listOf(
            "runtime_child_kill_mid_turn" to { ctx -> runtimeChildKill(ctx, midTurn = true) },
            "runtime_child_kill_idle" to { ctx -> runtimeChildKill(ctx, midTurn = false) },
        ),
        // Not part of `all` (Phase 4b Task 1, G17): the update test's two halves, run only by
        // scripts/emulator-release.sh --update, before and after the APK of the next versionCode
        // goes over this one.
        UPDATE_SEED to listOf("update_seed" to ::updateSeed),
        UPDATE_CHECK to listOf("update_check" to ::updateCheck),
        PERF to listOf(
            "boot_source" to { ctx -> bootTimes(ctx, source = true) },
            "boot_bytecode" to { ctx -> bootTimes(ctx, source = false) },
            "boot_bytecode_preinstalled" to { ctx -> bootTimes(ctx, source = false, preinstalled = true) },
            "render_ui_32k" to ::renderUi32k,
            "render_history" to ::renderHistory,
            // Phase 4 Task 11: the isolated runtime's cost, A B A B (M1–M4, M6, M7).
            "turn_times" to ::turnTimes,
        ),
    )

    private val running = AtomicBoolean(false)

    /**
     * Runs [suite] (`all` or a suite name) on the calling thread, logging each result, and
     * returns the `SELFTEST DONE` line. A run already in progress makes this one log nothing.
     */
    fun run(context: Context, suite: String): String {
        if (!running.compareAndSet(false, true)) {
            Log.w(TAG, "a self-test run is already in progress; ignoring suite $suite")
            return "already running"
        }
        try {
            return runSuite(Ctx(context.applicationContext, suite), suite)
        } finally {
            running.set(false)
        }
    }

    private fun pendingFile(context: Context) = File(context.filesDir, "selftest/pending.json")

    /**
     * Finishes a run that ended its own process: `filesDir/selftest/pending.json`
     * (`{"suite","test","passed","failed",...}`), written by [test] before it killed the
     * process, is removed, the test's continuation runs in the background, then the run's tests
     * after it (for `all`), and the run's `SELFTEST DONE` line follows (counting the results
     * logged before the kill).
     */
    fun resumePending(context: Context) {
        val pending = pendingFile(context)
        if (!pending.exists()) return
        val state = try {
            JSONObject(pending.readText())
        } catch (e: Exception) {
            Log.e(TAG, "FAIL resume: unreadable ${pending.path}: $e")
            null
        } finally {
            pending.delete()
        }
        val test = state?.optString("test")
        val continuation = continuations[test]
        if (state == null || continuation == null) {
            Log.e(TAG, "FAIL resume: no continuation for $state")
            val expected = state?.optString("suite")?.let { testsOf(it)?.size } ?: 0
            Log.i(TAG, "SELFTEST DONE passed=${state?.optInt("passed") ?: 0} failed=${(state?.optInt("failed") ?: 0) + 1} expected=$expected")
            return
        }
        Log.i(TAG, "INFO resume: $test (suite ${state.optString("suite")})")
        thread(name = "selftest-resume") {
            if (!running.compareAndSet(false, true)) return@thread
            try {
                logLastExit(context)
                val suite = state.getString("suite")
                val ctx = Ctx(context.applicationContext, suite, Counts(state.getInt("passed"), state.getInt("failed")))
                runTest(ctx, test!!) { continuation(ctx, state) }
                // The rest of the run; a test among them may end the process again.
                for ((name, next) in testsOf(suite).orEmpty().dropWhile { it.first != test }.drop(1)) {
                    runTest(ctx, name) { next(ctx) }
                }
                Log.i(TAG, done(ctx.counts, suite))
            } finally {
                running.set(false)
            }
        }
    }

    /**
     * Whether a pending continuation wants the in-app mock to stall again in this process
     * (`pending.json` `stallOnResume`), so it can look at the resumed turn while it runs.
     * Called by `DebugHooks.beforeInit`, before the core resumes anything.
     */
    fun stallOnResume(context: Context): Boolean = try {
        val pending = pendingFile(context)
        pending.exists() && JSONObject(pending.readText()).optBoolean("stallOnResume")
    } catch (e: Exception) {
        false
    }

    /** The second half of each test that kills its process, by test name. */
    private val continuations: Map<String, (Ctx, JSONObject) -> Unit> = mapOf(
        "kill_resume_via_alarm" to ::killResumeContinued,
        "export_inspect_restore" to ::exportInspectRestoreContinued,
        "user_stop_pauses" to ::userStopContinued,
        "codemode_kill_replay" to ::codemodeKillReplayContinued,
    )

    private const val PERF = "perf"
    private const val HTML_PERF = "htmlperf"
    private const val MMR_PROBE = "mmrprobe"
    private const val SPLIT_PROBE = "splitprobe"
    private const val SPLIT_LIFECYCLE = "splitlifecycle"
    private const val UPDATE_SEED = "update_seed"
    private const val UPDATE_CHECK = "update_check"
    /** The update test's conversation title (`mockSeedConversation`). */
    private const val UPDATE_TITLE = "update-check"

    private fun testsOf(suite: String) =
        if (suite == "all") {
            suites.filterKeys {
                it != PERF && it != HTML_PERF && it != MMR_PROBE && it != SPLIT_PROBE && it != SPLIT_LIFECYCLE &&
                    it != UPDATE_SEED && it != UPDATE_CHECK
            }.values.flatten()
        } else {
            suites[suite]
        }

    /** The run's last line; `expected` is [suite]'s test count (0 for an unknown suite). */
    private fun done(counts: Counts, suite: String) =
        "SELFTEST DONE passed=${counts.passed} failed=${counts.failed} expected=${testsOf(suite)?.size ?: 0}"

    /**
     * Stores the run's state in `pending.json` for [resumePending] (with [extra]'s fields), as
     * the last step before a test ends its process.
     */
    private fun writePending(ctx: Ctx, test: String, extra: JSONObject.() -> Unit = {}) {
        val pending = pendingFile(ctx.context)
        pending.parentFile!!.mkdirs()
        val state = JSONObject()
            .put("suite", ctx.suite)
            .put("test", test)
            .put("passed", ctx.counts.passed)
            .put("failed", ctx.counts.failed)
            .apply(extra)
        pending.writeText(state.toString())
    }

    private fun runSuite(ctx: Ctx, suite: String): String {
        val tests = testsOf(suite)
        val counts = ctx.counts
        logLastExit(ctx.context)
        if (tests == null) {
            Log.e(TAG, "FAIL $suite: unknown suite (known: all, ${suites.keys.joinToString()})")
            counts.failed++
        } else {
            Log.i(TAG, "INFO start: suite $suite, ${tests.size} tests, core ${Native.status()}")
            for ((name, test) in tests) {
                runTest(ctx, name) { test(ctx) }
            }
        }
        val done = done(counts, suite)
        Log.i(TAG, done)
        return done
    }

    private fun runTest(ctx: Ctx, name: String, test: () -> Unit) {
        val t0 = System.nanoTime()
        try {
            test()
            Log.i(TAG, "PASS $name (${(System.nanoTime() - t0) / 1_000_000} ms)")
            ctx.counts.passed++
        } catch (e: Throwable) {
            Log.e(TAG, "FAIL $name: ${oneLine(e)}")
            ctx.counts.failed++
        }
    }

    /**
     * The newest exit record of this app (Q7: a record for the README, not a test), logged at
     * every run start as `last exit: reason=<n> <description>`, with this process's start
     * record's `wasForceStopped()` (`UserStop`'s documented force-stop signal).
     */
    private fun logLastExit(context: Context) {
        val am = context.getSystemService(ActivityManager::class.java)
        val last = am.getHistoricalProcessExitReasons(context.packageName, 0, 1).firstOrNull()
        Log.i(TAG, if (last == null) "last exit: none" else "last exit: reason=${last.reason} ${last.description}")
        Log.i(TAG, "start after force stop: ${UserStop.startedAfterForceStop(context)}")
    }

    private fun oneLine(e: Throwable): String =
        (e.message ?: e.toString()).replace('\n', ' ').take(3000)

    private fun info(name: String, detail: String) {
        Log.i(TAG, "INFO $name: $detail")
    }

    /** `debugCall(op, args)`; an `{"error"}` result throws. */
    private fun call(op: String, args: JSONObject = JSONObject()): JSONObject {
        val out = JSONObject(DebugNative.debugCall(op, args.toString()))
        check(!out.has("error")) { "$op: ${out.getString("error")}" }
        return out
    }

    private fun probe(keys: File): JSONObject =
        JSONObject(DebugNative.debugCall("keystoreProbe", JSONObject().put("dir", keys.path).toString()))

    // --- the tests ---

    /**
     * Suite `perf`: `bootTimes` boots 5 fresh agents ([source] or bytecode) in
     * `cacheDir/boot-<i>` (with `/resources` unpacked before the clock starts when
     * [preinstalled]), each closed before the next, and logs the times, their median and the
     * median of each `Agent::start` phase.
     */
    private fun bootTimes(ctx: Ctx, source: Boolean, preinstalled: Boolean = false) {
        val out = call("bootTimes", JSONObject().put("n", 5).put("source", source).put("preinstalled", preinstalled))
        val ms = out.getJSONArray("ms").let { a -> (0 until a.length()).map { a.getDouble(it) } }
        check(ms.size == 5 && ms.all { it > 0 }) { "times $ms" }
        val phases = out.getJSONArray("phases").let { a ->
            (0 until a.length()).joinToString(" ") { val p = a.getJSONArray(it); "${p.getString(0)}=${"%.1f".format(p.getDouble(1))}" }
        }
        info(
            (if (source) "boot_source" else "boot_bytecode") + (if (preinstalled) "_preinstalled" else ""),
            "ms=${ms.map { "%.1f".format(it) }} median=${"%.1f".format(out.getDouble("median"))} " +
                "max=${"%.1f".format(ms.max())} phases: $phases",
        )
    }

    /**
     * Suite `perf`: `render_ui`'s parse (`compileUi`) of Express inputs up to its 32 KiB cap (one
     * long `Text`; a `Column` of many `Text`s at 16 and 32 KiB), timed in the runtime and around
     * the call, against the runtime's 2 s CPU slice. A case over the slice is recorded, not
     * failed (its `error` says so).
     */
    private fun renderUi32k(ctx: Ctx) {
        val cases = call("renderUiProbe", JSONObject()).getJSONArray("cases")
        val lines = (0 until cases.length()).map { i ->
            val c = cases.getJSONObject(i)
            check(c.getInt("bytes") <= 32 * 1024) { "case $c over 32 KiB" }
            "${c.getString("name")} ${c.getInt("bytes")} bytes: js=${c.get("jsMs")} ms call=${"%.1f".format(c.getDouble("callMs"))} ms " +
                (if (c.has("error")) "error=${c.getString("error")}" else "messages=${c.opt("messages")}")
        }
        info("render_ui_32k", lines.joinToString("; "))
    }

    /**
     * Suite `perf`: `render_ui` with earlier renders in its conversation (P9, 2026-12-03 Task 4):
     * the canvas rebuild from 0 to 8 earlier renders of about 64 KiB of dense components each,
     * then a 32 KiB dense parse against it. Recorded, not failed; `RENDER_HISTORY_BYTES` is set
     * from it (rebuild plus parse about 1 s).
     */
    private fun renderHistory(ctx: Ctx) {
        val cases = call("renderHistoryProbe", JSONObject()).getJSONArray("cases")
        val lines = (0 until cases.length()).map { i ->
            val c = cases.getJSONObject(i)
            "${c.optInt("renders")} renders ${c.optInt("bytes")} bytes: rebuild=${c.opt("rebuildMs")} ms " +
                "parse=${c.opt("parseMs")} ms call=${"%.1f".format(c.getDouble("callMs"))} ms" +
                (if (c.has("error")) " error=${c.getString("error")}" else "")
        }
        info("render_history", lines.joinToString("; "))
    }

    /** Turns per block of [turnTimes], of each kind. */
    private const val TURN_TIMES_TURNS = 10

    /** Turn T's first reply (its closing reply is half as long), and the long reply's chunks. */
    private const val TURN_T_CHUNKS = 200
    private const val LONG_REPLY_CHUNKS = 2000

    /**
     * Suite `perf` (Phase 4 Task 11, the design's "Measurement method"): the agent runtime in
     * process (A) and in the isolated `RuntimeService` (B), in blocks A B A B against the in-app
     * mock. Each block selects its mode (`selectRuntime`), boots 5 fresh agents with `/resources`
     * preinstalled (`bootTimes`, M3), then runs [TURN_TIMES_TURNS] turns T ([TURN_T_CHUNKS]
     * chunks, a `/workspace` write, `render_ui` and `tool_search`, then half as many chunks) and
     * as many long-reply turns ([LONG_REPLY_CHUNKS] chunks), 5 ms apart (`turnTimes`), and logs
     * each block (`block` lines). The last lines give each metric per mode, the mean of its two
     * blocks, and B minus A (`M1`..`M7` lines; M5 is suite `splitlifecycle`'s). A record, not a
     * gate: the decision is made from these lines (Decisions 8–10). Back to the isolated runtime,
     * the default (Task 12), at the end.
     */
    private fun turnTimes(ctx: Ctx) {
        val name = "turn_times"
        val blocks = mutableListOf<Pair<Boolean, JSONObject>>()
        try {
            for ((i, remote) in listOf(false, true, false, true).withIndex()) {
                call("selectRuntime", JSONObject().put("remote", remote))
                val boot = call("bootTimes", JSONObject().put("n", 5).put("source", false).put("preinstalled", true))
                val out = call(
                    "turnTimes",
                    JSONObject().put("turns", TURN_TIMES_TURNS).put("chunks", TURN_T_CHUNKS).put("longChunks", LONG_REPLY_CHUNKS),
                )
                out.put("bootMedianMs", boot.getDouble("median"))
                val mode = if (remote) "B(remote)" else "A(in-process)"
                for (kind in listOf("T", "long")) {
                    val b = out.getJSONObject(kind)
                    val turns = b.getJSONArray("turns")
                    for (t in 0 until turns.length()) {
                        val o = turns.getJSONObject(t)
                        info(
                            name,
                            "turn block=$i $mode kind=$kind #$t wall=${f1(o.getDouble("wallMs"))} serve=${f1(o.getDouble("serveMs"))} " +
                                "overhead=${f1(o.getDouble("overheadMs"))} firstToken=${o.opt("firstTokenMs")?.let { if (it is Number) f1(it.toDouble()) else "null" }} " +
                                "delay p50=${f1(o.getDouble("delayMedianMs"))} p95=${f1(o.getDouble("delayP95Ms"))} max=${f1(o.getDouble("delayMaxMs"))} " +
                                "chunks=${o.getInt("chunks")} unseen=${o.getInt("unseen")}",
                        )
                    }
                    info(
                        name,
                        "block $i $mode kind=$kind wall=${f1(b.getDouble("wallMedianMs"))} serve=${f1(b.getDouble("serveMedianMs"))} " +
                            "overhead=${f1(b.getDouble("overheadMedianMs"))} firstToken=${f1(b.getDouble("firstTokenMedianMs"))} " +
                            "delay p50=${f1(b.getDouble("delayMedianMs"))} p95=${f1(b.getDouble("delayP95Ms"))} unseen=${b.getInt("unseen")} " +
                            "callsPerTurn=${b.getJSONObject("callsPerTurn")}",
                    )
                    check(b.getInt("unseen") == 0) { "block $i $kind: ${b.getInt("unseen")} chunks never reached the feed" }
                }
                val mem = out.getJSONObject("memory")
                info(name, "block $i $mode boot=${f1(boot.getDouble("median"))} ms childPss=${mem.getLong("childPssKb")} KiB mainPss=${mem.getLong("mainPssKb")} KiB")
                blocks += remote to out
            }
        } finally {
            call("selectRuntime", JSONObject().put("remote", true))
        }
        // Each metric per mode: the mean of its two blocks.
        fun mean(remote: Boolean, f: (JSONObject) -> Double) =
            blocks.filter { it.first == remote }.map { f(it.second) }.average()
        fun line(metric: String, f: (JSONObject) -> Double) {
            val a = mean(false, f)
            val b = mean(true, f)
            info(name, "$metric A=${f1(a)} B=${f1(b)} added=${f1(b - a)}")
        }
        for (kind in listOf("T", "long")) {
            line("M1 $kind overhead ms") { it.getJSONObject(kind).getDouble("overheadMedianMs") }
            line("M2 $kind delay p50 ms") { it.getJSONObject(kind).getDouble("delayMedianMs") }
            line("M2 $kind delay p95 ms") { it.getJSONObject(kind).getDouble("delayP95Ms") }
            line("M7 $kind first token ms") { it.getJSONObject(kind).getDouble("firstTokenMedianMs") }
        }
        val crossings = mean(true) { o ->
            val c = o.getJSONObject("T").getJSONObject("callsPerTurn")
            c.keys().asSequence().sumOf { c.getJSONObject(it).getDouble("calls") }
        }
        info(name, "M1 T host calls per turn ${f1(crossings)}")
        line("M3 boot ms") { it.getDouble("bootMedianMs") }
        line("M4 main PSS KiB") { it.getJSONObject("memory").getLong("mainPssKb").toDouble() }
        info(name, "M4 child PSS KiB ${f1(mean(true) { it.getJSONObject("memory").getLong("childPssKb").toDouble() })}")
        for (kind in listOf("T", "long")) {
            val shares = mean(true) { o ->
                val c = o.getJSONObject(kind).getJSONObject("callsPerTurn")
                val all = c.keys().asSequence().sumOf { c.getJSONObject(it).getDouble("calls") }
                c.keys().asSequence().filter { it.startsWith("sql_") }.sumOf { c.getJSONObject(it).getDouble("calls") } / all
            }
            val fetch = mean(true) { o ->
                val c = o.getJSONObject(kind).getJSONObject("callsPerTurn")
                val all = c.keys().asSequence().sumOf { c.getJSONObject(it).getDouble("calls") }
                (c.optJSONObject("fetch_read")?.getDouble("calls") ?: 0.0) / all
            }
            info(name, "M6 $kind share sql_*=${f1(100 * shares)}% fetch_read=${f1(100 * fetch)}%")
        }
    }

    private fun f1(x: Double) = "%.1f".format(x)

    /**
     * Suites `lifecycle` and `splitlifecycle` (Phase 4 Tasks 11, 12; M5): on the isolated runtime
     * (the default), a scratch agent's runtime child is killed (`killRuntimeChild`: the core
     * closes its pipe and unbinds the service) [midTurn] (a stalled mock reply, committed, while
     * the child's engine runs a 1.5 s JS loop) or idle after a turn. Passes when the Harness
     * reopens in a fresh child (another pid): mid-turn, the in-flight turn finds the child dead;
     * idle, the agent notices the death itself, before any call, and the next call just works
     * (Task 12). The restart count rises by exactly one mid-turn and not at all when idle, and the
     * killed child's process is gone: its binder stops answering a ping within 5 s
     * ([RuntimeEvidence.killedChildAlive]). Logs the time from the kill to the reopened runtime.
     */
    private fun runtimeChildKill(ctx: Ctx, midTurn: Boolean) {
        val name = if (midTurn) "runtime_child_kill_mid_turn" else "runtime_child_kill_idle"
        // The default; set again in case an earlier op chose in process.
        call("selectRuntime", JSONObject().put("remote", true))
        val out = call("killRuntimeChild", JSONObject().put("midTurn", midTurn))
        info(name, out.toString())
        val before = out.getInt("before")
        val after = out.getInt("after")
        val expected = before + if (midTurn) 1 else 0
        check(after == expected) { "restarts $before -> $after, not $expected" }
        val first = out.optInt("firstPid", -1)
        val second = out.optInt("secondPid", -1)
        check(first > 0 && second > 0 && first != second) { "no fresh child: pids $first -> $second" }
        check(first != Process.myPid()) { "the killed runtime ran in the app's own process" }
        waitFor(5_000, "the killed child's process gone (pid $first)") { RuntimeEvidence.killedChildAlive(first) == false }
        info(name, "reopened ${f1(out.getDouble("reopenedMs"))} ms after the kill; child $first gone, fresh child $second")
    }

    /** A key file wrapped by the Keystore (kind 1) seals, reopens with a new cipher and opens. */
    private fun keystoreRoundtrip(ctx: Ctx) {
        val keys = File(ctx.freshDir("keystore-roundtrip"), "keys")
        val out = probe(keys)
        check(!out.has("error")) { "probe: ${out.getString("error")}" }
        check(out.getInt("kind") == 1) { "kind ${out.getInt("kind")}, not 1 (Keystore)" }
    }

    /**
     * Review Focus 3: the Keystore entry is gone but the key file stays. The next open fails
     * with an error naming `secret.key`, and the key file is left byte-identical.
     */
    private fun keystoreAliasMissing(ctx: Ctx) {
        val keys = File(ctx.freshDir("keystore-alias-missing"), "keys")
        val first = probe(keys)
        check(!first.has("error")) { "first probe: ${first.getString("error")}" }
        val keyFile = File(keys, "secret.key")
        val before = keyFile.readBytes()
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        ks.deleteEntry(PROBE_ALIAS)
        check(!ks.containsAlias(PROBE_ALIAS)) { "$PROBE_ALIAS still exists after deleteEntry" }
        val second = probe(keys)
        val error = second.optString("error")
        check(error.isNotEmpty()) { "the probe succeeded without its Keystore key: $second" }
        check(error.contains("secret.key")) { "the error does not name secret.key: $error" }
        check(keyFile.readBytes().contentEquals(before)) { "the key file changed" }
        info("keystore_alias_missing", error)
    }

    /** The linked SQLite is built without `load_extension` (core/.cargo/config.toml). */
    private fun sqliteNoLoadExtension(ctx: Ctx) {
        val options = call("sqliteOptions").getJSONArray("options").strings()
        check(options.contains("OMIT_LOAD_EXTENSION")) { "no OMIT_LOAD_EXTENSION in $options" }
        check(options.none { it.startsWith("ENABLE_LOAD_EXTENSION") }) {
            "ENABLE_LOAD_EXTENSION in $options"
        }
    }

    /** Durable's storage suite over the SQLite facade in a locked scratch data directory. */
    private fun storageConformance(ctx: Ctx) {
        val dir = ctx.freshDir("storage")
        val out = call(
            "storageConformance",
            JSONObject().put("dir", dir.path).put("source", ctx.asset("conformance.mjs")),
        )
        // Checked in Rust with conformance::check_storage_result, as on Linux.
        info("storage_conformance", out.getString("summary"))
    }

    /** Durable's `ExecutionEnv` suite on Android (1a R-d), checked exactly as on Linux. */
    private fun envConformance(ctx: Ctx) {
        val out = JSONObject(
            DebugNative.debugCall(
                "envConformance",
                JSONObject().put("source", ctx.asset("conformance.mjs")).toString(),
            ),
        )
        out.optJSONObject("result")?.let { info("env_conformance", "result $it") }
        check(!out.has("error")) { out.getString("error") }
        info("env_conformance", out.getString("summary"))
    }

    /** A turn with the dummy key, answered by the in-app mock through the bytecode bundle. */
    private fun turnAgainstMock(ctx: Ctx) {
        storeTestKey()
        val out = call("turn", JSONObject().put("text", "hello"))
        check(out.getString("outcome") == "answered") { "turn: $out" }
        val transcript = out.getJSONArray("transcript")
        val last = transcript.getJSONArray(transcript.length() - 1)
        check(last.getString(0) == "assistant" && last.getString(1) == MockProvider.KEYED_ANSWER) {
            "last transcript entry: $last"
        }
    }

    /**
     * The update test's first half (G17), on version n: the dummy key, then a conversation titled
     * [UPDATE_TITLE], a sealed secret and an `Always` grant (`mockSeedConversation`).
     */
    private fun updateSeed(ctx: Ctx) {
        storeTestKey()
        val out = call("mockSeedConversation", JSONObject().put("title", UPDATE_TITLE))
        info("update_seed", "conversation ${out.getString("conversationId")}, grant ${out.get("grantId")}")
        // The list is the runtime's next `ui_conversations` push, so the new title shows up a moment later.
        var back = JSONObject()
        waitFor(30_000, "the conversation $UPDATE_TITLE in the list", { back.toString() }) {
            back = call("mockSeedReadBack", JSONObject().put("title", UPDATE_TITLE))
            back.getBoolean("conversation")
        }
        check(back.getBoolean("secret") && back.getBoolean("grant")) {
            "seeded data does not read back before the update: $back"
        }
    }

    /**
     * The update test's second half (G17), on version n+1 installed over n: the core runs with no
     * refusal (no `failed` status: the data dir opens, the Keystore-wrapped data key unwraps), the
     * conversation [UPDATE_TITLE] is listed, the sealed secret opens to its value and the grant is
     * in force. Stores no key: everything must come from n's data.
     */
    private fun updateCheck(ctx: Ctx) {
        var status = JSONObject()
        waitFor(60_000, "a running core after the update", { status.toString() }) {
            status = JSONObject(DebugNative.debugCall("status", "{}"))
            val error = status.optString("error")
            // Until the init has run there is no core to ask; any other error is a refusal.
            check(error.isEmpty() || error == "the core is not initialized") { "the core refused n's data: $error" }
            status.optString("status") == "running"
        }
        var back = JSONObject()
        waitFor(30_000, "the conversation $UPDATE_TITLE in the list", { back.toString() }) {
            back = call("mockSeedReadBack", JSONObject().put("title", UPDATE_TITLE))
            back.getBoolean("conversation")
        }
        check(back.getBoolean("secret")) { "the sealed secret does not open to its value after the update: $back" }
        check(back.getBoolean("grant")) { "the grant is not in force after the update: $back" }
        val after = back.getJSONObject("status")
        check(!after.has("error") && after.optString("status") == "running") { "status after the read-back: $after" }
        info("update_check", "titles ${back.getJSONArray("titles")}")
    }

    /**
     * A first-start unpack of the bundled `/resources` archive into a scratch directory (plan 1d
     * Task 4, E2); logs `resources_unpack_ms=<n>` for the plan's measurement.
     */
    private fun resourcesUnpack(ctx: Ctx) {
        val out = call("resourcesUnpack", JSONObject().put("dir", ctx.freshDir("resources").path))
        check(out.getBoolean("unpacked") && out.getBoolean("readme")) { "resourcesUnpack: $out" }
        Log.i(TAG, "resources_unpack_ms=${out.getLong("ms")}")
    }

    /**
     * Stores the dummy key (the mock must be up), checks the agent runs, and makes sure a
     * conversation is shown for the turns: a fresh install has no default model and shows none
     * (spec C5), so the first call opens one on the keyed row's model (`ensureConversation`).
     */
    private fun storeTestKey() {
        DebugHooks.mockError?.let { throw IllegalStateException(it) }
        val stored = JSONObject(Native.setProviderKey(TEST_KEY))
        check(!stored.has("error")) { "setProviderKey: ${stored.getString("error")}" }
        check(stored.optString("status") == "running") { "after setProviderKey: $stored" }
        val shown = call("ensureConversation")
        if (shown.getBoolean("created")) info("conversation", "opened ${shown.getString("conversationId")}")
    }

    private fun mock(): MockProvider =
        DebugHooks.mock ?: throw IllegalStateException(DebugHooks.mockError ?: "the mock is not running")

    /** Polls [cond] every 100 ms for up to [ms]; throws naming [what] if it never holds. */
    /** [waitFor], with [state] (read at the timeout) in the failure message. */
    private fun waitFor(ms: Long, what: String, state: () -> String, cond: () -> Boolean) {
        try {
            waitFor(ms, what, cond)
        } catch (e: IllegalStateException) {
            throw IllegalStateException("${e.message}; showing: ${state()}")
        }
    }

    private fun waitFor(ms: Long, what: String, cond: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + ms
        while (!cond()) {
            check(SystemClock.elapsedRealtime() < end) { "no $what within $ms ms" }
            Thread.sleep(100)
        }
    }

    private fun transcript(): List<List<String>> {
        val t = call("transcript").getJSONArray("transcript")
        return (0 until t.length()).map { t.getJSONArray(it).strings() }
    }

    // --- suite lifecycle (spec §7.1) ---

    /**
     * During a stalled turn the service runs, the wakelock is held and the heartbeat alarm is
     * armed one heartbeat ahead: the debug APK's (`heartbeat` op, ~10 s), less up to a tick and a
     * slow poll as read here.
     */
    private fun activeTurnArmsHeartbeat(ctx: Ctx) {
        storeTestKey()
        mock().armStall()
        var out: JSONObject? = null
        var error: Throwable? = null
        val turn = thread(name = "selftest-stalled-turn") {
            try {
                out = call("turn", JSONObject().put("text", MockProvider.STALL_MARKER))
            } catch (e: Throwable) {
                error = e
            }
        }
        try {
            waitFor(8_000, "service, wakelock and alarm during the turn") {
                AgentService.running && Waker.wakelockHeld() && Waker.armedAtMs(ctx.context) != null
            }
            val ahead = Waker.armedAtMs(ctx.context)!! - System.currentTimeMillis()
            val hb = call("heartbeat")
            val heartbeat = hb.getLong("heartbeatMs")
            val tick = hb.getLong("tickMs")
            info("active_turn_arms_heartbeat", "alarm armed ${ahead} ms ahead (heartbeat $heartbeat ms, tick $tick ms)")
            check(tick < heartbeat) { "the tick ($tick ms) is not under the heartbeat ($heartbeat ms)" }
            // Rust computes the alarm from its own `now` when it arms it, which comes before this
            // reading by up to a tick (each tick re-arms it) plus however long the poll above took
            // to see it (up to ~1 s on a slow emulator). So it may read up to a tick and a few
            // seconds under the heartbeat, never over.
            check(ahead in heartbeat - tick - 2_000..heartbeat + 1_000) {
                "the alarm is ${ahead} ms ahead, not ~$heartbeat ms"
            }
        } finally {
            turn.join(MockProvider.STALL_MS + 20_000)
        }
        error?.let { throw it }
        check(out?.getString("outcome") == "answered") { "turn: $out" }
    }

    /** After an answered turn, nothing is due: the service stops and the alarm is cancelled. */
    private fun idleStopsService(ctx: Ctx) {
        storeTestKey()
        val out = call("turn", JSONObject().put("text", "hello"))
        check(out.getString("outcome") == "answered") { "turn: $out" }
        waitFor(5_000, "stopped service, released wakelock and no alarm") {
            !AgentService.running && !Waker.wakelockHeld() && !Waker.isArmed(ctx.context)
        }
    }

    /**
     * Plan 2h Task 10 (C4): the sign-in service goes foreground (its `sign-in` notification is
     * posted) through the helper `HostChannel.openSignIn` uses, and `endSignIn`'s stop ends it.
     */
    private fun signInService(ctx: Ctx) {
        val app = ctx.context
        val nm = app.getSystemService(NotificationManager::class.java)
        fun posted() = nm.activeNotifications.any { it.notification.channelId == SignInService.CHANNEL }
        try {
            SignInService.start(app, "TestProvider")
            waitFor(5_000, "sign-in service foreground with its notification") { SignInService.running && posted() }
            val n = nm.activeNotifications.first { it.notification.channelId == SignInService.CHANNEL }.notification
            check(n.extras.getString(Notification.EXTRA_TITLE) == "Signing in to TestProvider…") { "title: ${n.extras}" }
            SignInService.stop(app)
            waitFor(5_000, "sign-in service stopped, notification gone") { !SignInService.running && !posted() }
        } finally {
            SignInService.stop(app)
        }
    }

    /**
     * Q9, Review Focus 4: Rust's offset (bionic `localtime_r`, what the budget's local day
     * uses) equals Kotlin's `TimeZone.getDefault()`, now and half a year on (the other side of
     * any DST change).
     */
    private fun clockMatchesPlatform(ctx: Ctx) {
        val now = System.currentTimeMillis()
        val zone = TimeZone.getDefault()
        for (at in listOf(now, now + 182L * 24 * 3_600_000)) {
            val rust = call("clockOffset", JSONObject().put("atMs", at)).getInt("offsetSecs")
            val kotlin = zone.getOffset(at) / 1000
            check(rust == kotlin) { "at $at: Rust offset $rust s, Kotlin ${zone.id} $kotlin s" }
        }
        info("clock_matches_platform", "zone ${zone.id}, offset ${zone.getOffset(now) / 1000} s")
    }

    /**
     * Q13: an alarm stored in prefs `waker` is armed again by `BOOT_COMPLETED`, deterministic:
     * arm, cancel, put the time back in the prefs (as a reboot leaves them), deliver the boot.
     */
    private fun bootRearmsAlarm(ctx: Ctx) {
        val app = ctx.context
        val at = System.currentTimeMillis() + 10 * 60_000
        try {
            Waker.apply(app, false, -1, at)
            check(Waker.armedAtMs(app) == at) { "armed at ${Waker.armedAtMs(app)}, not $at" }
            Waker.apply(app, false, -1, -1)
            check(!Waker.isArmed(app)) { "still armed after the cancel" }
            app.getSharedPreferences("waker", Context.MODE_PRIVATE).edit().putLong("alarmAtMs", at).commit()
            PlatformReceiver().onReceive(app, Intent(Intent.ACTION_BOOT_COMPLETED))
            check(Waker.isArmed(app)) { "BOOT_COMPLETED did not arm the alarm" }
            check(Waker.armedAtMs(app) == at) { "re-armed at ${Waker.armedAtMs(app)}, not $at" }
        } finally {
            Waker.apply(app, false, -1, -1)
        }
    }

    /**
     * Review Focus 3, the alarm side: an alarm in a process whose core could not be installed
     * (its key file did not open, as in `keystore_alias_missing`) turns everything off and
     * starts nothing, so no service, wakelock or alarm is left on for good. Deterministic:
     * service, wakelock and alarm on, then the alarm delivered with `coreReady = false`.
     */
    private fun alarmWithoutCoreDisarms(ctx: Ctx) {
        val app = ctx.context
        try {
            Waker.apply(app, true, 60_000, System.currentTimeMillis() + 10 * 60_000)
            waitFor(5_000, "service, wakelock and alarm on") {
                AgentService.running && Waker.wakelockHeld() && Waker.isArmed(app)
            }
            PlatformReceiver.onAlarm(app, coreReady = false)
            waitFor(5_000, "no service, wakelock or alarm after the alarm without a core") {
                !AgentService.running && !Waker.wakelockHeld() && !Waker.isArmed(app)
            }
        } finally {
            Waker.apply(app, false, -1, -1)
        }
    }

    /**
     * Kill mid-turn, recovered by the heartbeat alarm. Starts a stalled turn, goes to the home
     * screen, waits 3 s, writes `pending.json` and kills the process; [killResumeContinued]
     * runs at the next start.
     */
    private fun killResumeViaAlarm(ctx: Ctx) {
        storeTestKey()
        val before = transcript().size
        val pending = pendingFile(ctx.context)
        pending.parentFile!!.mkdirs()
        val state = JSONObject()
            .put("suite", ctx.suite)
            .put("test", "kill_resume_via_alarm")
            .put("passed", ctx.counts.passed)
            .put("failed", ctx.counts.failed)
            .put("before", before)
            .put("stallOnResume", true)
        try {
            mock().armStall()
            thread(name = "selftest-killed-turn") {
                try {
                    call("turn", JSONObject().put("text", MockProvider.STALL_MARKER))
                } catch (e: Throwable) {
                    Log.w(TAG, "the turn to be killed ended: $e")
                }
            }
            // Home first: a process killed under a visible activity is restarted at once to
            // show it again (start reason LAUNCHER); in the background only the alarm brings
            // it back.
            ctx.context.startActivity(
                Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
            Thread.sleep(3_000)
            check(AgentService.running && Waker.isArmed(ctx.context)) {
                "before the kill: service running ${AgentService.running}, alarm armed ${Waker.isArmed(ctx.context)}"
            }
            val killedAt = System.currentTimeMillis()
            pending.writeText(state.put("killedAtMs", killedAt).toString())
            info("kill_resume_via_alarm", "killing the process mid-turn; alarm due in ${Waker.armedAtMs(ctx.context)!! - killedAt} ms")
            Process.killProcess(Process.myPid())
            Thread.sleep(10_000)
            error("the process survived killProcess")
        } catch (e: Throwable) {
            pending.delete()
            throw e
        }
    }

    /**
     * After the kill: this process was started by the alarm; the core resumes the turn on its
     * own (its model call stalls again, `stallOnResume`). Waits for `running`, checks the
     * service, wakelock and a future alarm during the resumed turn, waits for the answer and an
     * idle wake, then checks the transcript gained exactly the stalled message and its answer,
     * all within [RECOVERY_MS] of the kill.
     */
    private fun killResumeContinued(ctx: Ctx, state: JSONObject) {
        val killedAt = state.getLong("killedAtMs")
        val before = state.getInt("before")
        val startedAt = System.currentTimeMillis() - (SystemClock.elapsedRealtime() - Process.getStartElapsedRealtime())
        val am = ctx.context.getSystemService(ActivityManager::class.java)
        // Guarded as UserStop guards its read: Android 16 has thrown BadParcelableException from a
        // start record; a failed read logs and reads as no start reason (P28).
        val start = UserStop.readOrNull { am.getHistoricalProcessStartReasons(1).firstOrNull() }
            .also { if (it == null) Log.w(TAG, "kill_resume_via_alarm: the start records could not be read") }
        info("kill_resume_via_alarm", "process started ${startedAt - killedAt} ms after the kill; start reason ${start?.reason}")
        start?.let {
            check(it.reason == ApplicationStartInfo.START_REASON_ALARM) { "process start reason ${it.reason}, not the alarm" }
        }
        waitFor(60_000, "status running") { JSONObject(Native.status()).optString("status") == "running" }
        // The resumed turn stalls again (stallOnResume): during it the service runs, the
        // wakelock is held and the heartbeat is armed. The start did not cancel or stop them.
        waitFor(MockProvider.STALL_MS - 2_000, "service, wakelock and alarm during the resumed turn") {
            AgentService.running && Waker.wakelockHeld() &&
                (Waker.armedAtMs(ctx.context) ?: 0) > System.currentTimeMillis()
        }
        check(transcript().drop(before).none { it.firstOrNull() == "assistant" }) {
            "the turn was answered before the check; the stall did not hold it"
        }
        val want = listOf(listOf("user", MockProvider.STALL_MARKER), listOf("assistant", MockProvider.KEYED_ANSWER))
        var added: List<List<String>> = emptyList()
        waitFor(60_000, "answer to the interrupted turn") {
            added = transcript().drop(before)
            added.any { it.firstOrNull() == "assistant" }
        }
        val answeredAt = System.currentTimeMillis()
        check(added == want) { "transcript since the kill test: $added, not $want" }
        waitFor(10_000, "idle wake after the answer") {
            val plan = JSONObject(Native.status()).optJSONObject("plan")
            plan != null && !plan.getBoolean("service") && !AgentService.running
        }
        info(
            "kill_resume_via_alarm",
            "restart to answered ${answeredAt - startedAt} ms; kill to answered ${answeredAt - killedAt} ms",
        )
        check(answeredAt - killedAt < RECOVERY_MS) { "recovered ${answeredAt - killedAt} ms after the kill, not within $RECOVERY_MS" }
    }

    /**
     * The user's Stop mid-turn (spec §7.1, the user journey "User Stop"): during a stalled turn
     * the run's driver force-stops the app (`terminate-app`, which records
     * `REASON_USER_REQUESTED`, as the Task Manager's Stop does) and then starts the process
     * without opening the app (`pidroid-debug://resume`); [userStopContinued] runs there.
     */
    private fun userStopPauses(ctx: Ctx) {
        storeTestKey()
        val before = transcript().size
        val requests = mock().served()
        try {
            mock().armStall()
            thread(name = "selftest-stopped-turn") {
                try {
                    call("turn", JSONObject().put("text", MockProvider.STALL_MARKER))
                } catch (e: Throwable) {
                    Log.w(TAG, "the turn to be stopped ended: $e")
                }
            }
            // (In `all` this runs in the process the alarm started, in the background, where the
            // service may not start: only the model request is waited for.)
            waitFor(10_000, "the stalled turn's request") { mock().served() > requests }
            writePending(ctx, "user_stop_pauses") { put("before", before) }
            // The driver's commands (see scripts/emulator-selftest.sh): a Stop, then a start
            // that is not an app open.
            Log.i(TAG, "DRIVE ${System.currentTimeMillis()} terminate ; sleep 3 ; open pidroid-debug://resume")
            Thread.sleep(60_000)
            error("the app was not stopped within 60 s (is the run's driver running?)")
        } catch (e: Throwable) {
            pendingFile(ctx.context).delete()
            throw e
        }
    }

    /**
     * After the Stop: this start is paused (the core neither resumes the turn nor calls the
     * model, and arms nothing) until the app is opened; opening MainActivity resumes the turn,
     * which is then answered.
     */
    private fun userStopContinued(ctx: Ctx, state: JSONObject) {
        val before = state.getInt("before")
        check(UserStop.isPaused(ctx.context)) { "the start after the Stop is not paused" }
        Thread.sleep(8_000)
        val status = JSONObject(Native.status())
        check(status.optString("status") == "paused") { "status while paused: $status" }
        check(mock().served() == 0L) { "${mock().served()} model requests while paused" }
        check(!AgentService.running && !Waker.isArmed(ctx.context)) {
            "while paused: service running ${AgentService.running}, alarm armed ${Waker.isArmed(ctx.context)}"
        }
        // The user opens the app.
        ctx.context.startActivity(Intent(ctx.context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        waitFor(30_000, "status running after the app opened") {
            JSONObject(Native.status()).optString("status") == "running"
        }
        val want = listOf(listOf("user", MockProvider.STALL_MARKER), listOf("assistant", MockProvider.KEYED_ANSWER))
        var added: List<List<String>> = emptyList()
        waitFor(60_000, "the stopped turn answered after the app opened", { "$added" }) {
            added = transcript().drop(before)
            added.any { it.firstOrNull() == "assistant" }
        }
        check(added == want) { "transcript since the Stop: $added, not $want" }
    }

    // --- suite splitprobe (Phase 4 Task 1, the M5 lifecycle probe) ---

    /** How long `runtime_child_importance` polls the child after Home, one sample a minute. */
    private const val PROBE_MINUTES = 11

    /** The minute after Home at which `runtime_child_importance` sends one memory warning. */
    private const val MEMWARN_MINUTE = 5

    /**
     * How far above the main process's adj the runtime child may sit (ruling, Task 1 fix round 1):
     * AOSP 16's `OomAdjuster` adds one for a bound isolated process ("Make bound isolated
     * processes have slightly worse score than their client").
     */
    private const val ISOLATED_ADJ_MARGIN = 1

    /**
     * AOSP `ProcessList.VISIBLE_APP_ADJ` (100). `OomAdjuster.computeServiceHostOomAdjLSP` holds a
     * plain-bound service of a client below `PERCEPTIBLE_APP_ADJ` at `max(clientAdj,
     * VISIBLE_APP_ADJ)`, so just after Home (main still at 50) the child reads 100: the visible
     * band, not a demotion (ruling, Task 1 fix round 1b).
     */
    private const val VISIBLE_APP_ADJ = 100

    /** The highest adj the runtime child may have against the main's [main] (ruling, fix round 1b). */
    private fun childAdjLimit(main: Int): Int = maxOf(main + ISOLATED_ADJ_MARGIN, VISIBLE_APP_ADJ)

    /** How long the probe's mock turn holds `AgentService` in the foreground. */
    private const val PROBE_STALL_MS = 12 * 60_000L

    /** This process's `/proc/self/oom_score_adj`. */
    private fun ownAdj(): Int = File("/proc/self/oom_score_adj").readText().trim().toInt()

    /** This process's `ActivityManager.RunningAppProcessInfo.importance`. */
    private fun ownImportance(): Int =
        ActivityManager.RunningAppProcessInfo().also { ActivityManager.getMyMemoryState(it) }.importance

    /** `IRuntime.probe()`'s `"<pid> <oom_score_adj>"`. */
    private fun probeOf(b: RuntimeClient.Bound): Pair<Int, Int> =
        b.service.probe().trim().split(' ').let { it[0].toInt() to it[1].toInt() }

    /**
     * M5 (Phase 4 Task 1): a stalled mock turn holds `AgentService` in the foreground for 12
     * minutes (re-armed, with a new turn, at any minute it has ended early). Three
     * [RuntimeService] instances are bound and probed against this process's own
     * `oom_score_adj`: `child` with [RuntimeClient.BIND_FLAGS] (no `BIND_NOT_PERCEPTIBLE`, the one
     * judged), `important` with `BIND_AUTO_CREATE or BIND_IMPORTANT` (the brief's fallback) and
     * `control` with `BIND_AUTO_CREATE or BIND_NOT_PERCEPTIBLE` (as codemode's). Then the driver
     * presses Home and each is probed once a minute for [PROBE_MINUTES] minutes, with one memory
     * warning at minute [MEMWARN_MINUTE]. Passes when `child` is alive at every sample (same pid,
     * no `DeadObjectException`: `child killed after <m> min`) and its adj is at most
     * `max(main + 1, VISIBLE_APP_ADJ)` ([childAdjLimit]) at every sample after Home (the
     * controller's rulings, Task 1 fix rounds 1 and 1b: AOSP 16's `OomAdjuster` gives a bound
     * isolated process its client's adj plus one, so "at most the main's" cannot hold on API 36,
     * and holds a plain-bound child at [VISIBLE_APP_ADJ] while the main is below it). The strict comparison is still
     * logged (`strict` line). The other two are logged, not judged. All samples are taken before
     * the verdict, and `adj_series` lines record them for the perf file. The stalled turn is
     * released at the end (`releaseStall`), so it does not outlive the test.
     */
    private fun runtimeChildImportance(ctx: Ctx) {
        val name = "runtime_child_importance"
        storeTestKey()
        var turn: Thread? = null
        var turns = 0
        fun startTurn() {
            mock().armStall(PROBE_STALL_MS)
            turns++
            turn = thread(name = "selftest-probe-turn-$turns") {
                try {
                    call("turn", JSONObject().put("text", MockProvider.STALL_MARKER))
                } catch (e: Throwable) {
                    Log.w(TAG, "the probe's turn ended: $e")
                }
            }
        }
        startTurn()
        waitFor(10_000, "AgentService in the foreground during the turn") { AgentService.running }
        val variants = linkedMapOf(
            "child" to RuntimeClient.BIND_FLAGS,
            "important" to (Context.BIND_AUTO_CREATE or Context.BIND_IMPORTANT),
            "control" to (Context.BIND_AUTO_CREATE or Context.BIND_NOT_PERCEPTIBLE),
        )
        val bound = linkedMapOf<String, RuntimeClient.Bound>()
        try {
            for ((v, flags) in variants) bound[v] = RuntimeClient.bind(ctx.context, "runtime_probe_$v", flags)
            Thread.sleep(2_000) // the adj follows the bind
            val first = bound.mapValues { probeOf(it.value) }
            val pids = first.mapValues { it.value.first }
            info(
                name,
                "foreground: main adj ${ownAdj()} importance ${ownImportance()}; " +
                    first.entries.joinToString(" ") { (v, p) -> "$v(flags=${variants[v]}) pid ${p.first} adj ${p.second}" },
            )
            Log.i(TAG, "DRIVE ${System.currentTimeMillis()} home")
            waitFor(30_000, "the app out of the foreground after Home") {
                ownImportance() > ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
            }
            val home = SystemClock.elapsedRealtime()
            val series = variants.keys.associateWith { mutableListOf<String>() }
            val mains = mutableListOf<Int>()
            val dead = mutableMapOf<String, Int>()
            val above = mutableListOf<String>() // child adj > main adj (strict, logged)
            val beyond = mutableListOf<String>() // child adj > childAdjLimit(main) (judged)
            for (minute in 1..PROBE_MINUTES) {
                val due = home + minute * 60_000L
                while (SystemClock.elapsedRealtime() < due) Thread.sleep((due - SystemClock.elapsedRealtime()).coerceIn(1, 1_000))
                if (turn?.isAlive != true) {
                    info(name, "minute $minute: the turn ended early; re-arming the stall with a new turn")
                    startTurn()
                    waitFor(10_000, "AgentService in the foreground again") { AgentService.running }
                }
                val main = ownAdj()
                mains += main
                val parts = mutableListOf("main=$main")
                for ((v, b) in bound) {
                    if (v in dead) {
                        parts += "$v=dead"
                        series[v]!! += "dead"
                        continue
                    }
                    val sample = try {
                        probeOf(b)
                    } catch (e: android.os.DeadObjectException) {
                        null
                    }
                    if (sample == null || sample.first != pids[v]) {
                        // Dead, or restarted by BIND_AUTO_CREATE under a new pid: either way killed.
                        dead[v] = minute - 1
                        info(name, "$v killed after ${minute - 1} min" + (sample?.let { " (restarted as pid ${it.first})" } ?: ""))
                        parts += "$v=dead"
                        series[v]!! += "dead"
                        continue
                    }
                    parts += "$v=${sample.second}"
                    series[v]!! += "${sample.second}"
                    if (v == "child" && sample.second > main) above += "m$minute ${sample.second}>$main"
                    if (v == "child" && sample.second > childAdjLimit(main)) beyond += "m$minute ${sample.second}>${childAdjLimit(main)}"
                }
                info(name, "sample m$minute ${parts.joinToString(" ")} svc=${AgentService.running} imp=${ownImportance()}")
                if (minute == MEMWARN_MINUTE) Log.i(TAG, "DRIVE ${System.currentTimeMillis()} memwarn")
            }
            info(name, "adj_series main: ${mains.joinToString(",")} (turns $turns)")
            for ((v, s) in series) {
                info(name, "adj_series $v flags=${variants[v]} alive=${dead[v] ?: PROBE_MINUTES} min: ${s.joinToString(",")}")
            }
            info(
                name,
                "strict (child adj <= main adj): " +
                    if (above.isEmpty()) "met at every sample" else "not met at ${above.size} of $PROBE_MINUTES samples: ${above.joinToString("; ")}",
            )
            dead["child"]?.let { throw IllegalStateException("child killed after $it min") }
            check(beyond.isEmpty()) {
                "child (flags ${RuntimeClient.BIND_FLAGS}) adj above max(main + $ISOLATED_ADJ_MARGIN, $VISIBLE_APP_ADJ) at ${beyond.size} of $PROBE_MINUTES samples: ${beyond.joinToString("; ")}"
            }
        } finally {
            bound.values.forEach { it.close() }
            // End the stalled turn: it would otherwise hold AgentService for the rest of its 12 minutes.
            try {
                mock().releaseStall()
                turn?.join(30_000)
            } catch (e: Throwable) {
                Log.w(TAG, "releasing the probe's turn: $e")
            }
        }
    }

    // --- codemode (plan 2c Task 11): suites core and lifecycle ---

    /** The spec §4 / plan 2c Task 11 bound on `Native.status()` while a script spins. */
    private const val STATUS_MS = 250L

    /** `codemode_stop_ms`'s bound: from Stop until the child's process is gone. */
    private const val STOP_MS = 500.0

    /** How far past the compute limit the native spin may end (start-up and the kill). */
    private const val SPIN_SLACK_MS = 2_000L

    /** The approval ids pending in the running agent for [tool]. */
    private fun pendingFor(tool: String): List<String> {
        val list = call("pending").getJSONArray("approvals")
        return (0 until list.length()).map { list.getJSONObject(it) }
            .filter { it.optString("tool") == tool }.map { it.getString("id") }
    }

    private fun debugCount(): Int = call("debugCountValue").getInt("count")

    private fun goHome(ctx: Ctx) {
        ctx.context.startActivity(
            Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
    }

    /**
     * Suite `core`: the codemode child's process is sandboxed. The test binds the app's own
     * `CodemodeService` (the manifest entry every script runs in) with the debug-only extra
     * [DebugHooks.CODEMODE_ISOLATION_EXTRA]; that process reports, instead of serving a script,
     * its UID, whether it is isolated, a TCP connect to the in-app mock on 127.0.0.1 and an open
     * of a file this test wrote in the app's `filesDir` (which the app itself reads). Pass: an
     * isolated process under a UID and pid not the app's, and both the connect and the open
     * refused.
     */
    private fun codemodeChildIsolated(ctx: Ctx) {
        val app = ctx.context
        val probe = File(app.filesDir, "selftest/codemode-isolation.txt")
        probe.parentFile!!.mkdirs()
        probe.writeText("app data")
        check(probe.readText() == "app data") { "the app cannot read its own probe file" }
        val connected = CompletableFuture<ICodemode>()
        val conn = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, binder: IBinder) {
                connected.complete(ICodemode.Stub.asInterface(binder))
            }

            override fun onServiceDisconnected(name: ComponentName) {
                connected.completeExceptionally(IllegalStateException("disconnected"))
            }
        }
        val executor = Executors.newSingleThreadExecutor()
        val intent = Intent(app, CodemodeService::class.java)
            .putExtra(DebugHooks.CODEMODE_ISOLATION_EXTRA, probe.path)
        try {
            check(app.bindIsolatedService(intent, Context.BIND_AUTO_CREATE, "codemodeprobe${SystemClock.uptimeMillis()}", executor, conn)) {
                "bindIsolatedService refused"
            }
            val service = connected.get(10, TimeUnit.SECONDS)
            val (read, write) = ParcelFileDescriptor.createPipe()
            write.close()
            val out = read.use { service.open(it) } ?: error("the probe returned no pipe")
            val report = JSONObject(ParcelFileDescriptor.AutoCloseInputStream(out).use { it.readBytes().decodeToString() })
            info("codemode_child_isolated", "app uid ${Process.myUid()} pid ${Process.myPid()}; child $report")
            check(report.getBoolean("isolated")) { "the child is not an isolated process: $report" }
            check(report.getInt("uid") != Process.myUid() && report.getInt("pid") != Process.myPid()) {
                "the child runs as the app: $report"
            }
            check(report.getString("net").startsWith("refused")) { "the child reached the network: $report" }
            check(report.getString("data").startsWith("refused")) { "the child opened the app's data: $report" }
        } finally {
            try {
                app.unbindService(conn)
            } catch (e: IllegalArgumentException) {
                // Never bound.
            }
            executor.shutdown()
            probe.delete()
        }
    }

    /**
     * Suite `core`: the JS runtime's child process is sandboxed (Phase 4 Task 7, preflight F9).
     * The test binds the app's own `RuntimeService` (the manifest entry extension tests run in)
     * with the debug-only extra [DebugHooks.RUNTIME_ISOLATION_EXTRA]; on [IRuntime.serve] that
     * process reports, instead of serving, its UID, pid, whether it is isolated and the errno of
     * an open of the app's data dir, which the app itself lists. Pass: an isolated process under
     * a UID and pid not the app's, and that open refused with `EACCES` or `ENOENT` (on API 36 the
     * dir is not visible to the child at all).
     */
    private fun runtimeChildIsolated(ctx: Ctx) {
        val app = ctx.context
        val dataDir = app.dataDir
        check(dataDir.list() != null) { "the app cannot list its own data dir ${dataDir.path}" }
        val connected = CompletableFuture<IRuntime>()
        val conn = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, binder: IBinder) {
                connected.complete(IRuntime.Stub.asInterface(binder))
            }

            override fun onServiceDisconnected(name: ComponentName) {
                connected.completeExceptionally(IllegalStateException("disconnected"))
            }
        }
        val executor = Executors.newSingleThreadExecutor()
        val intent = Intent(app, RuntimeService::class.java)
            .putExtra(DebugHooks.RUNTIME_ISOLATION_EXTRA, dataDir.path)
        try {
            check(app.bindIsolatedService(intent, Context.BIND_AUTO_CREATE, "runtimeprobe${SystemClock.uptimeMillis()}", executor, conn)) {
                "bindIsolatedService refused"
            }
            val service = connected.get(10, TimeUnit.SECONDS)
            val (inRead, inWrite) = ParcelFileDescriptor.createPipe()
            val (outRead, outWrite) = ParcelFileDescriptor.createPipe()
            inWrite.close()
            try {
                service.serve(inRead, outWrite, 0)
            } finally {
                inRead.close()
                outWrite.close()
            }
            val text = ParcelFileDescriptor.AutoCloseInputStream(outRead).use { it.readBytes().decodeToString() }
            val report = JSONObject(text.ifEmpty { "{}" })
            info("runtime_child_isolated", "app uid ${Process.myUid()} pid ${Process.myPid()}; child $report")
            check(report.optBoolean("isolated")) { "the child is not an isolated process: $report" }
            check(report.getInt("uid") != Process.myUid() && report.getInt("pid") != Process.myPid()) {
                "the child runs as the app: $report"
            }
            // API 36 hides other apps' data dirs from an isolated process (app data isolation:
            // its mount namespace has no such path), so the open fails ENOENT, as
            // `codemode_child_isolated`'s does; EACCES where the path is visible. Anything else
            // (it opened) fails.
            check(report.getString("data") in setOf("EACCES", "ENOENT")) {
                "the child's open of the app's data dir was not refused (EACCES or ENOENT): $report"
            }
        } finally {
            try {
                app.unbindService(conn)
            } catch (e: IllegalArgumentException) {
                // Never bound.
            }
            executor.shutdown()
        }
    }

    /**
     * Suite `core`: the measurements (debug op `codemodeProbe`, logged as
     * `codemode_spawn_ms=`, `codemode_roundtrip_ms=`, `codemode_reference_ms=`,
     * `codemode_stop_ms=`), then a turn whose script spins in native work
     * ([MockProvider.CODEMODE_SPIN_MARKER]). Pass: `codemode_stop_ms` under [STOP_MS]; while the
     * script spins, each of 20 `Native.status()` calls returns within [STATUS_MS]; the spin ends
     * (the next model request, carrying the tool's result) within the compute limit plus
     * [SPIN_SLACK_MS] of the model's call, and the result names the compute limit.
     */
    private fun codemodeSpinResponsive(ctx: Ctx) {
        val probe = call("codemodeProbe")
        val computeMs = probe.getLong("computeMs")
        Log.i(TAG, "codemode_spawn_ms=${"%.1f".format(probe.getDouble("spawnMedianMs"))} spawns=${probe.getJSONArray("spawnMs")}")
        Log.i(TAG, "codemode_roundtrip_ms=${"%.3f".format(probe.getDouble("roundtripMs"))} total=${"%.1f".format(probe.getDouble("roundtripTotalMs"))}")
        Log.i(
            TAG,
            "codemode_reference_ms=${"%.1f".format(probe.getDouble("referenceMs"))} wall=${"%.1f".format(probe.getDouble("referenceWallMs"))} " +
                "bytes=${probe.getLong("referenceBytes")} payload=${probe.getLong("referencePayloadBytes")} kept=${probe.getLong("referenceKept")}",
        )
        Log.i(TAG, "codemode_stop_ms=${"%.1f".format(probe.getDouble("stopMs"))} compute_ms=$computeMs")
        check(probe.getDouble("stopMs") < STOP_MS) { "codemode_stop_ms ${probe.getDouble("stopMs")}, not under $STOP_MS" }

        storeTestKey()
        val before = transcript().size
        val requests = mock().served()
        var out: JSONObject? = null
        var error: Throwable? = null
        val turn = thread(name = "selftest-codemode-spin") {
            try {
                out = call("turn", JSONObject().put("text", MockProvider.CODEMODE_SPIN_MARKER))
            } catch (e: Throwable) {
                error = e
            }
        }
        try {
            waitFor(20_000, "the model's codemode call") { mock().served() > requests }
            val called = SystemClock.elapsedRealtime()
            // The child started and spins.
            Thread.sleep(1_500)
            val times = (1..20).map {
                val t0 = SystemClock.elapsedRealtime()
                val status = JSONObject(Native.status())
                val ms = SystemClock.elapsedRealtime() - t0
                check(status.optString("status") == "running") { "status during the spin: $status" }
                Thread.sleep(100)
                ms
            }
            check(mock().served() == requests + 1) { "the script ended before the 20 status calls" }
            info("codemode_spin_responsive", "status ms $times")
            check(times.all { it < STATUS_MS }) { "a status call took ${times.max()} ms" }
            waitFor(computeMs + SPIN_SLACK_MS + 10_000, "the spin's end") { mock().served() > requests + 1 }
            val ended = SystemClock.elapsedRealtime() - called
            info("codemode_spin_responsive", "the spin ended $ended ms after the call (compute limit $computeMs ms)")
            check(ended in computeMs..(computeMs + SPIN_SLACK_MS)) {
                "the spin ended $ended ms after the call, not within $SPIN_SLACK_MS ms past the $computeMs ms limit"
            }
        } finally {
            turn.join(30_000)
        }
        error?.let { throw it }
        val added = transcript().drop(before)
        val limit = "Execution exceeded its compute time of $computeMs ms"
        check(added.any { it.firstOrNull() == "assistant" && it.getOrNull(1)?.contains(limit) == true }) {
            "no \"$limit\" in the answer: $added (turn $out)"
        }
    }

    /**
     * Suite `lifecycle`: a script waiting on its card lets PiDroid stop, then resumes (journey
     * J25; owner answer 2). The model calls `codemode` with Task 9's kill script
     * ([MockProvider.CODEMODE_KILL_MARKER]): it counts once, then its `write` waits on a card. With
     * the UI detached (Home), within 60 s the service has stopped, the wakelock is released and
     * the agent is suspended. The test writes `pending.json`, asks the run's driver to start the
     * process again (`open pidroid-debug://resume`, not an app open) and kills its process;
     * [codemodeKillReplayContinued] answers there.
     */
    private fun codemodeKillReplay(ctx: Ctx) {
        storeTestKey()
        val before = transcript().size
        val countBefore = debugCount()
        try {
            thread(name = "selftest-codemode-kill") {
                try {
                    call("turn", JSONObject().put("text", MockProvider.CODEMODE_KILL_MARKER))
                } catch (e: Throwable) {
                    Log.w(TAG, "the turn to be killed ended: $e")
                }
            }
            goHome(ctx)
            var cards: List<String> = emptyList()
            waitFor(30_000, "the script's write card") {
                cards = pendingFor("write")
                cards.isNotEmpty()
            }
            check(cards.size == 1) { "write cards: $cards" }
            check(debugCount() == countBefore + 1) { "debug_count ran ${debugCount() - countBefore} times before the card" }
            val carded = SystemClock.elapsedRealtime()
            waitFor(
                60_000,
                "the agent suspended, the service stopped and the wakelock released",
                { "service ${AgentService.running}, wakelock ${Waker.wakelockHeld()}, ${call("suspended")}" },
            ) {
                !AgentService.running && !Waker.wakelockHeld() && call("suspended").getBoolean("suspended")
            }
            info("codemode_kill_replay", "suspended ${SystemClock.elapsedRealtime() - carded} ms after the card")
            writePending(ctx, "codemode_kill_replay") {
                put("before", before)
                put("countBefore", countBefore)
                put("approval", cards[0])
                put("killedAtMs", System.currentTimeMillis())
            }
            // The driver starts the next process once this one is gone (not an app open).
            Log.i(TAG, "DRIVE ${System.currentTimeMillis()} sleep 5 ; open pidroid-debug://resume")
            Process.killProcess(Process.myPid())
            Thread.sleep(10_000)
            error("the process survived killProcess")
        } catch (e: Throwable) {
            pendingFile(ctx.context).delete()
            throw e
        }
    }

    /**
     * After the kill: answers the card `Allow once` (`Native.answerApproval`, the notification
     * action's path). Pass: the replayed script completes (`Script completed`, no divergence),
     * `debug_count` ran once in all, and the answer is in within [RECOVERY_MS] of the restart.
     */
    private fun codemodeKillReplayContinued(ctx: Ctx, state: JSONObject) {
        val killedAt = state.getLong("killedAtMs")
        val before = state.getInt("before")
        val countBefore = state.getInt("countBefore")
        val id = state.getString("approval")
        val startedAt = System.currentTimeMillis() - (SystemClock.elapsedRealtime() - Process.getStartElapsedRealtime())
        info("codemode_kill_replay", "process started ${startedAt - killedAt} ms after the kill")
        waitFor(60_000, "status running") { JSONObject(Native.status()).optString("status") == "running" }
        var answered = JSONObject()
        waitFor(30_000, "the answer taken", { "$answered" }) {
            answered = JSONObject(Native.answerApproval(id, true, "once"))
            answered.optBoolean("ok")
        }
        var added: List<List<String>> = emptyList()
        waitFor(60_000, "the replayed script's result", { "$added" }) {
            added = transcript().drop(before)
            added.any { it.firstOrNull() == "assistant" && it.getOrNull(1)?.contains("Script completed") == true }
        }
        val answeredAt = System.currentTimeMillis()
        info("codemode_kill_replay", "restart to answered ${answeredAt - startedAt} ms; transcript since: $added")
        check(added.none { it.getOrNull(1)?.contains("different path") == true }) { "the replay diverged: $added" }
        check(debugCount() == countBefore + 1) { "debug_count ran ${debugCount() - countBefore} times, not once" }
        check(answeredAt - startedAt < RECOVERY_MS) { "answered ${answeredAt - startedAt} ms after the restart, not within $RECOVERY_MS" }
    }

    // --- suite saf (/shared over the Storage Access Framework, spec §7.4) ---

    private const val TREE = "testdocs"

    /** A `vfs_*` call that JS would see fail with [code]. */
    private class VfsFailure(val code: String, message: String) : Exception("$code: $message")

    /** Host function [fn] with [args] (and [data] as buffer 0): its value, or a [VfsFailure]. */
    private fun vfsCall(fn: String, args: JSONObject, data: String? = null): Pair<Any?, JSONArray> {
        val req = JSONObject().put("fn", fn).put("args", args)
        data?.let { req.put("data", it) }
        val out = call("vfs", req)
        val reply = out.getJSONObject("ok")
        if (!reply.getBoolean("ok")) {
            val e = reply.getJSONObject("error")
            throw VfsFailure(e.getString("code"), e.getString("message"))
        }
        return reply.opt("value") to out.getJSONArray("bufs")
    }

    private fun vfs(fn: String, args: JSONObject, data: String? = null): Any? = vfsCall(fn, args, data).first

    private fun path(p: String) = JSONObject().put("path", p)

    /** The whole (small) file at [p], through a binary reader. */
    private fun vfsRead(p: String): String {
        val id = (vfs("vfs_open_reader", path(p).put("noFollow", false)) as JSONObject).get("id")
        try {
            val bufs = vfsCall("vfs_reader_read", JSONObject().put("id", id).put("offset", 0).put("length", 1 shl 20)).second
            return bufs.getString(0)
        } finally {
            vfs("vfs_reader_close", JSONObject().put("id", id))
        }
    }

    /** Runs [f], which must fail with [code] and a message containing [contains]. */
    private fun expectFailure(code: String, contains: String = "", f: () -> Unit) {
        try {
            f()
        } catch (e: VfsFailure) {
            check(e.code == code && e.message!!.contains(contains)) { "want $code ($contains), got ${e.message}" }
            return
        }
        error("succeeded; want $code ($contains)")
    }

    /** A `Native` JSON reply that must not be an error. */
    private fun native(what: String, out: String): JSONObject {
        val o = JSONObject(out)
        check(!o.has("error")) { "$what: ${o.getString("error")}" }
        return o
    }

    /**
     * A running agent and a fresh, empty test tree added as the user's pick would add it:
     * [SafTrees.add] (no persisted grant for the app's own provider, Q12), then
     * `Native.addSharedTree`. Any earlier `testdocs` tree and its grants are forgotten first.
     */
    private fun addTestTree(ctx: Ctx): File {
        storeTestKey()
        TestDocumentsProvider.duplicate = null
        val base = TestDocumentsProvider.base(ctx.context).apply {
            deleteRecursively()
            mkdirs()
        }
        SafTrees.forget(ctx.context, TREE)
        native("forgetSharedTree", Native.forgetSharedTree(TREE))
        val added = SafTrees.add(ctx.context, TestDocumentsProvider.treeUri(ctx.context))
        check(added.name == TREE && added.fresh) { "the test tree was added as $added, not a fresh $TREE" }
        native("addSharedTree", Native.addSharedTree(added.name))
        return base
    }

    /** Under an Always write grant (Q8): mkdir, write, read back, list, remove recursively. */
    private fun safRoundtrip(ctx: Ctx) {
        val base = addTestTree(ctx)
        call("grantAlways", JSONObject().put("verb", "write").put("path", "/fs/shared/$TREE"))
        vfs("vfs_mkdir", path("/shared/$TREE/d").put("recursive", false))
        vfs("vfs_write", path("/shared/$TREE/d/a.txt").put("data", JSONObject().put("\$buf", 0)).put("append", false), "hi")
        check(File(base, "d/a.txt").readText() == "hi") { "on disk: ${File(base, "d/a.txt").takeIf { it.exists() }?.readText()}" }
        check(vfsRead("/shared/$TREE/d/a.txt") == "hi") { "read back something else" }
        val list = vfs("vfs_list", path("/shared/$TREE/d")) as JSONArray
        check(list.length() == 1) { "list: $list" }
        val e = list.getJSONObject(0)
        check(e.getString("name") == "a.txt" && e.getString("kind") == "file" && e.getLong("size") == 2L) { "entry: $e" }
        vfs("vfs_remove", path("/shared/$TREE/d").put("recursive", true).put("force", false))
        expectFailure("not_found") { vfs("vfs_info", path("/shared/$TREE/d")) }
        check(!File(base, "d").exists()) { "d is still on disk" }
    }

    /**
     * Picking grants read; `Native.forgetSharedTree` alone (the tree stays registered, Q12) makes
     * the same read `CapabilityRequired`, refused before the provider is asked anything.
     */
    private fun safReadGrantFromPick(ctx: Ctx) {
        val base = addTestTree(ctx)
        File(base, "r.txt").writeText("picked")
        check(vfsRead("/shared/$TREE/r.txt") == "picked") { "read something else" }
        native("forgetSharedTree", Native.forgetSharedTree(TREE))
        check(SafTrees.all(ctx.context).containsKey(TREE)) { "the tree is no longer registered" }
        val before = TestDocumentsProvider.calls.get()
        expectFailure("permission_denied", "CapabilityRequired") { vfsRead("/shared/$TREE/r.txt") }
        val asked = TestDocumentsProvider.calls.get() - before
        check(asked == 0) { "the provider was asked $asked times for a refused read" }
    }

    /** Review Focus 5: two children with one display name are refused, never the first match. */
    private fun safDuplicateNames(ctx: Ctx) {
        val base = addTestTree(ctx)
        File(base, "dup.txt").writeText("one")
        TestDocumentsProvider.duplicate = "${TestDocumentsProvider.ROOT_DOC}/dup.txt"
        try {
            val names = (vfs("vfs_list", path("/shared/$TREE")) as JSONArray).let { a ->
                (0 until a.length()).map { a.getJSONObject(it).getString("name") }
            }
            check(names.count { it == "dup.txt" } == 2) { "listing: $names" }
            expectFailure("invalid", "ambiguous") { vfsRead("/shared/$TREE/dup.txt") }
        } finally {
            TestDocumentsProvider.duplicate = null
        }
    }

    /** Review Focus 5: a document deleted outside the app is `not_found`. */
    private fun safMissingDocument(ctx: Ctx) {
        val base = addTestTree(ctx)
        val f = File(base, "gone.txt").apply { writeText("soon gone") }
        check(vfsRead("/shared/$TREE/gone.txt") == "soon gone") { "read something else" }
        check(f.delete()) { "could not delete ${f.path}" }
        expectFailure("not_found") { vfsRead("/shared/$TREE/gone.txt") }
    }

    // --- suite notify (approval notifications, spec §7.3, §7.9) ---

    private fun approvalJson(id: String, onceAllowed: Boolean = true, siteAllowed: Boolean = false): JSONObject = JSONObject()
        .put("id", id)
        .put("tool", "write")
        .put("title", "PiDroid asks: write")
        .put("text", "Write files at /files/notes.md")
        .put("onceAllowed", onceAllowed)
        .put("siteAllowed", siteAllowed)

    /**
     * Checks [action] answers approval [id] with [allow] (and [site]): unlock required, and an
     * immutable broadcast `PendingIntent` that is the one for the explicit [ApprovalReceiver] intent.
     */
    private fun checkAnswerAction(ctx: Ctx, action: Notification.Action, id: String, allow: Boolean, site: Boolean = false) {
        val title = action.title.toString()
        check(action.isAuthenticationRequired) { "$title does not require unlock" }
        val pi = action.actionIntent
        check(pi.isImmutable) { "$title: the PendingIntent is mutable" }
        check(pi.isBroadcast) { "$title: the PendingIntent is not a broadcast" }
        val intent = ApprovalNotifier.answerIntent(ctx.context, id, allow, site)
        check(intent.component?.className == ApprovalReceiver::class.java.name) { "$title: intent for ${intent.component}" }
        val same = PendingIntent.getBroadcast(
            ctx.context,
            ApprovalNotifier.requestCode(id, allow, site),
            intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_NO_CREATE,
        )
        check(same != null && same == pi) { "$title: its PendingIntent does not target ApprovalReceiver for ($id, $allow, $site)" }
    }

    /**
     * "Allow once" and "Deny", each needing unlock, each an immutable PendingIntent to
     * [ApprovalReceiver] with its own request code; a `request_grant` card (`onceAllowed`
     * false) gets only "Deny". A web page request (`siteAllowed`) also gets "Allow site for 1 hour",
     * unlock required too, answering with scope `site-1h`. Tapping opens the Inbox (an
     * immutable activity intent).
     */
    private fun approvalActionsRequireUnlock(ctx: Ctx) {
        val n = ApprovalNotifier.build(ctx.context, approvalJson("apr_test"))
        check(n.channelId == ApprovalNotifier.CHANNEL) { "channel ${n.channelId}" }
        check(n.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() == "PiDroid asks: write") {
            "title ${n.extras.getCharSequence(Notification.EXTRA_TITLE)}"
        }
        val actions = n.actions.orEmpty().toList()
        check(actions.map { it.title.toString() } == listOf("Allow once", "Deny")) { "actions ${actions.map { it.title }}" }
        checkAnswerAction(ctx, actions[0], "apr_test", allow = true)
        checkAnswerAction(ctx, actions[1], "apr_test", allow = false)
        check(ApprovalNotifier.requestCode("apr_test", true) != ApprovalNotifier.requestCode("apr_test", false)) {
            "one request code for both actions"
        }
        val open = n.contentIntent
        check(open != null && open.isImmutable && open.isActivity) { "content intent $open" }
        // The lock screen shows the public version only: no tool name or parameters.
        check(n.visibility == Notification.VISIBILITY_PRIVATE) { "visibility ${n.visibility}" }
        val public = n.publicVersion
        val publicTitle = public?.extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString()
        check(publicTitle == "PiDroid needs your approval") { "public title $publicTitle" }
        check(public?.extras?.getCharSequence(Notification.EXTRA_TEXT) == null) { "public text ${public?.extras?.getCharSequence(Notification.EXTRA_TEXT)}" }

        val grant = ApprovalNotifier.build(ctx.context, approvalJson("apr_grant", onceAllowed = false))
        val only = grant.actions.orEmpty().toList()
        check(only.map { it.title.toString() } == listOf("Deny")) { "request_grant actions ${only.map { it.title }}" }
        checkAnswerAction(ctx, only[0], "apr_grant", allow = false)

        // A web page request: "Allow site for 1 hour" between the two, with its own request code.
        val page = ApprovalNotifier.build(ctx.context, approvalJson("apr_page", siteAllowed = true))
        val three = page.actions.orEmpty().toList()
        check(three.map { it.title.toString() } == listOf("Allow once", "Allow site for 1 hour", "Deny")) {
            "page actions ${three.map { it.title }}"
        }
        checkAnswerAction(ctx, three[0], "apr_page", allow = true)
        checkAnswerAction(ctx, three[1], "apr_page", allow = true, site = true)
        checkAnswerAction(ctx, three[2], "apr_page", allow = false)
        val codes = listOf(
            ApprovalNotifier.requestCode("apr_page", true),
            ApprovalNotifier.requestCode("apr_page", true, site = true),
            ApprovalNotifier.requestCode("apr_page", false),
        )
        check(codes.toSet().size == 3) { "request codes $codes" }
        check(ApprovalReceiver.scope(allow = true, site = true) == "site-1h") { "site scope" }
        check(ApprovalReceiver.scope(allow = true, site = false) == "once") { "page scope" }
        check(ApprovalReceiver.scope(allow = false, site = false) == "once") { "deny scope" }
        // A `request_grant` card for a page takes no once at all, so no site action either.
        val grantPage = ApprovalNotifier.build(ctx.context, approvalJson("apr_grant_page", onceAllowed = false, siteAllowed = true))
        val deny = grantPage.actions.orEmpty().map { it.title.toString() }
        check(deny == listOf("Deny")) { "request_grant page actions $deny" }
    }

    /** Whether the awake cap's notification is showing. */
    private fun awakeShown(ctx: Ctx): Boolean =
        ctx.context.getSystemService(NotificationManager::class.java).activeNotifications
            .any { it.tag == AwakeNotifier.NOTIFICATION_TAG && it.id == AwakeNotifier.NOTIFICATION_ID }

    /**
     * Plan 2a Task 3: the awake cap's notification, on channel `agent`, has one action, Keep
     * going: unlock required, an immutable broadcast to the explicit [AwakeReceiver]. With the
     * core paused (`awakePause`, as if the hour had run out) Rust posts it; a Keep going that
     * arrives while locked is refused and leaves it; one delivered to the receiver clears the
     * pause in Rust, which removes the notification, and the agent keeps running.
     */
    private fun keepGoingResumes(ctx: Ctx) {
        val n = AwakeNotifier.build(ctx.context)
        check(n.channelId == AgentService.CHANNEL) { "channel ${n.channelId}" }
        check(n.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() == AwakeNotifier.TITLE) { "title" }
        val actions = n.actions.orEmpty().toList()
        check(actions.map { it.title.toString() } == listOf("Keep going")) { "actions ${actions.map { it.title }}" }
        val action = actions[0]
        check(action.isAuthenticationRequired) { "Keep going does not require unlock" }
        val pi = action.actionIntent
        check(pi.isImmutable && pi.isBroadcast) { "Keep going: PendingIntent $pi" }
        check(AwakeNotifier.keepGoingIntent(ctx.context).component?.className == AwakeReceiver::class.java.name) { "intent target" }
        check(AwakeNotifier.keepGoingPending(ctx.context, PendingIntent.FLAG_NO_CREATE) == pi) { "Keep going does not target AwakeReceiver" }
        val open = n.contentIntent
        check(open != null && open.isImmutable && open.isActivity) { "content intent $open" }

        storeTestKey()
        try {
            call("awakePause")
            waitFor(10_000, "the awake cap notification posted by the core") { awakeShown(ctx) }
            check(!AwakeReceiver.keepGoing(locked = true) { Native.keepGoing() }) { "kept going while locked" }
            Thread.sleep(500)
            check(awakeShown(ctx)) { "the notification went away after a locked Keep going" }
            AwakeReceiver().onReceive(ctx.context, AwakeNotifier.keepGoingIntent(ctx.context))
            waitFor(10_000, "the core removing the notification after Keep going") { !awakeShown(ctx) }
            val status = JSONObject(Native.status()).getString("status")
            check(status == "running") { "status after Keep going: $status" }
        } finally {
            Native.keepGoing()
        }
    }

    /** `HostBridge.showApprovals`'s JSON for [list] and [more] approvals past it. */
    private fun approvalsJson(list: List<JSONObject>, more: Int = 0): String =
        JSONObject().put("approvals", JSONArray(list)).put("more", more).toString()

    private fun pendingIds(): List<String> {
        val a = call("pending").getJSONArray("approvals")
        return (0 until a.length()).map { a.getJSONObject(it).getString("id") }
    }

    /**
     * No grant on `/files`: the mock's tool write parks the turn on one approval. "Allow once"
     * delivered to a fresh [ApprovalReceiver] answers it: within 10 s nothing is pending and the
     * write happened (`/files/notes.md` reads `hi`); the turn then ends with the mock's answer.
     */
    private fun notificationAnswerReachesCore(ctx: Ctx) {
        storeTestKey()
        check(pendingIds().isEmpty()) { "approvals pending before the test: ${pendingIds()}" }
        val out = call("turn", JSONObject().put("text", MockProvider.TOOL_WRITE_MARKER))
        check(out.getString("outcome") == "parked") { "turn: $out" }
        val pending = call("pending").getJSONArray("approvals")
        check(pending.length() == 1) { "pending: $pending" }
        val approval = pending.getJSONObject(0)
        check(approval.getString("tool") == "write") { "pending: $approval" }
        val id = approval.getString("id")
        // An answer that arrives while the device is locked (a listener firing the
        // PendingIntent without the unlock prompt) is refused and leaves the approval pending.
        check(!ApprovalReceiver.answer(ctx.context, id, allow = true, locked = true)) { "answered while locked" }
        Thread.sleep(500)
        check(pendingIds() == listOf(id)) { "after the locked answer: ${pendingIds()}" }
        // Rust decides: `site-1h` on a request that is not a web page is refused.
        check(!ApprovalReceiver.answer(ctx.context, id, allow = true, locked = false, site = true)) { "a site answer for a file write" }
        check(pendingIds() == listOf(id)) { "after the site answer: ${pendingIds()}" }
        ApprovalReceiver().onReceive(ctx.context, ApprovalNotifier.answerIntent(ctx.context, id, allow = true))
        waitFor(10_000, "no pending approval after Allow once") { pendingIds().isEmpty() }
        var text: String? = null
        waitFor(10_000, "/files/notes.md reading hi") {
            text = try {
                vfsRead("/files/notes.md")
            } catch (e: VfsFailure) {
                null
            }
            text == "hi"
        }
        waitFor(10_000, "the turn's answer after the tool ran") {
            transcript().lastOrNull() == listOf("assistant", MockProvider.KEYED_ANSWER)
        }
    }

    /** The approval notifications showing now: their tags (approval ids). */
    private fun shownApprovals(ctx: Ctx): Set<String> =
        ctx.context.getSystemService(NotificationManager::class.java).activeNotifications
            .filter { it.notification.channelId == ApprovalNotifier.CHANNEL && !isGroupSummary(it.notification) }
            .mapNotNull { it.tag }
            .filter { it.startsWith("apr_") || it == ApprovalNotifier.MORE_TAG }
            .toSet()

    /** Every notification of this app now, as `tag(channel)`, for failure messages. */
    private fun shownTags(ctx: Ctx): String =
        ctx.context.getSystemService(NotificationManager::class.java).activeNotifications
            .joinToString { "${it.tag}(${it.notification.channelId}${if (isGroupSummary(it.notification)) ", summary" else ""})" }

    /**
     * Whether [n] is a group summary: Android's autogroup summary (tag `ranker_group`) copies a
     * child's channel and content intent, so the helpers that list ours skip it.
     */
    private fun isGroupSummary(n: Notification): Boolean = (n.flags and Notification.FLAG_GROUP_SUMMARY) != 0

    /**
     * `post` shows nothing while the app is in the foreground and one notification per approval
     * in the background, plus one summary while more are pending; `foreground()` is true while
     * this self-test activity is started.
     */
    private fun shownOnlyInBackground(ctx: Ctx) {
        check(ctx.context.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) {
            "POST_NOTIFICATIONS is not granted (emulator-selftest.sh grants it)"
        }
        check(ApprovalNotifier.foreground()) { "foreground() is false while the self-test activity is started" }
        val ids = listOf("apr_bg_1", "apr_bg_2")
        val json = approvalsJson(ids.map { approvalJson(it) })
        try {
            ApprovalNotifier.post(ctx.context, json, foreground = true)
            Thread.sleep(1_000)
            check(shownApprovals(ctx).isEmpty()) { "shown in the foreground: ${shownApprovals(ctx)}" }
            ApprovalNotifier.post(ctx.context, json, foreground = false)
            waitFor(5_000, "one notification per approval in the background") { shownApprovals(ctx) == ids.toSet() }
            check(ids.all { ApprovalNotifier.hasAlerted(it) }) { "not marked as alerted" }
            // Swiped away, then re-posted (say after a background switch): shown again, silently.
            ctx.context.getSystemService(NotificationManager::class.java).cancel("apr_bg_1", 1)
            waitFor(5_000, "apr_bg_1 gone after the swipe") { "apr_bg_1" !in shownApprovals(ctx) }
            ApprovalNotifier.post(ctx.context, json, foreground = false)
            waitFor(5_000, "apr_bg_1 re-posted", { shownTags(ctx) }) { shownApprovals(ctx) == ids.toSet() }
            val reposted = ctx.context.getSystemService(NotificationManager::class.java).activeNotifications
                .first { it.tag == "apr_bg_1" }.notification
            // NotificationCompat.setSilent: a member of group GROUP_KEY_SILENT that only a summary
            // (never posted) may alert for. Android 16 recognizes that group when posting
            // (AOSP android16-release Notification.fixSilentGroup, called by
            // NotificationManagerService): it clears the group and sets its hidden FLAG_SILENT.
            val silentGroup = reposted.group == NotificationCompat.GROUP_KEY_SILENT ||
                (reposted.group == null && (reposted.flags and FLAG_SILENT) != 0)
            check(reposted.groupAlertBehavior == Notification.GROUP_ALERT_SUMMARY && silentGroup) {
                "the re-post alerts again (group ${reposted.group}, flags ${reposted.flags}, alert ${reposted.groupAlertBehavior})"
            }
            val first = ApprovalNotifier.build(ctx.context, approvalJson("apr_x"))
            check(first.groupAlertBehavior == Notification.GROUP_ALERT_ALL && first.group == null) { "a first post is silent" }
            // One approval left the list: its notification goes, the other stays.
            ApprovalNotifier.post(ctx.context, approvalsJson(listOf(approvalJson("apr_bg_2"))), foreground = false)
            waitFor(5_000, "only apr_bg_2 after apr_bg_1 left the list") { shownApprovals(ctx) == setOf("apr_bg_2") }
            check(!ApprovalNotifier.hasAlerted("apr_bg_1") && ApprovalNotifier.hasAlerted("apr_bg_2")) {
                "the alerted set was not pruned to the list"
            }
            // Past the oldest five, one summary counts the rest; it goes when none are left.
            ApprovalNotifier.post(ctx.context, approvalsJson(listOf(approvalJson("apr_bg_2")), more = 3), foreground = false)
            val more = setOf("apr_bg_2", ApprovalNotifier.MORE_TAG)
            waitFor(5_000, "the summary next to apr_bg_2") { shownApprovals(ctx) == more }
            val summary = ctx.context.getSystemService(NotificationManager::class.java).activeNotifications
                .first { it.tag == ApprovalNotifier.MORE_TAG }.notification
            val title = summary.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()
            check(title == "3 more approvals waiting") { "summary title $title" }
            check(summary.actions.isNullOrEmpty()) { "the summary has actions" }
            check(summary.contentIntent?.isActivity == true) { "the summary does not open the app" }
            ApprovalNotifier.post(ctx.context, approvalsJson(listOf(approvalJson("apr_bg_2"))), foreground = false)
            waitFor(5_000, "the summary gone at more = 0") { shownApprovals(ctx) == setOf("apr_bg_2") }
        } finally {
            ApprovalNotifier.post(ctx.context, approvalsJson(emptyList()), foreground = false)
        }
        waitFor(5_000, "no approval notification after an empty list") { shownApprovals(ctx).isEmpty() }
    }

    /** Whether [n] was posted silently (`NotificationCompat.setSilent`, as Android 16 records it). */
    private fun isSilent(n: Notification): Boolean {
        // NotificationCompat.setSilent: a member of group GROUP_KEY_SILENT that only a summary
        // (never posted) may alert for; Android 16 clears that group when posting and sets its
        // hidden FLAG_SILENT instead (see shownOnlyInBackground).
        val silentGroup = n.group == NotificationCompat.GROUP_KEY_SILENT ||
            (n.group == null && (n.flags and FLAG_SILENT) != 0)
        return n.groupAlertBehavior == Notification.GROUP_ALERT_SUMMARY && silentGroup
    }

    /**
     * 1c carry-over: the "N more approvals waiting" summary alerts once. Swiped away and posted
     * again while `more` stays above 0, it comes back silently; once `more` was 0, it alerts again.
     */
    private fun summaryRepostIsSilent(ctx: Ctx) {
        val nm = ctx.context.getSystemService(NotificationManager::class.java)
        val list = listOf(approvalJson("apr_sum_1"))
        fun summary(): Notification? = nm.activeNotifications.firstOrNull { it.tag == ApprovalNotifier.MORE_TAG }?.notification
        try {
            // `more` at 0 first: the summary has not alerted.
            ApprovalNotifier.post(ctx.context, approvalsJson(emptyList()), foreground = false)
            ApprovalNotifier.post(ctx.context, approvalsJson(list, more = 2), foreground = false)
            waitFor(5_000, "the summary") { summary() != null }
            check(!isSilent(summary()!!)) { "the first summary is silent" }
            nm.cancel(ApprovalNotifier.MORE_TAG, 1)
            waitFor(5_000, "the summary gone after the swipe") { summary() == null }
            ApprovalNotifier.post(ctx.context, approvalsJson(list, more = 2), foreground = false)
            waitFor(5_000, "the summary re-posted") { summary() != null }
            val reposted = summary()!!
            check(isSilent(reposted)) {
                "the re-posted summary alerts again (group ${reposted.group}, flags ${reposted.flags}, alert ${reposted.groupAlertBehavior})"
            }
            // `more` back at 0 clears the mark: the next summary alerts.
            ApprovalNotifier.post(ctx.context, approvalsJson(list), foreground = false)
            waitFor(5_000, "the summary gone at more = 0") { summary() == null }
            ApprovalNotifier.post(ctx.context, approvalsJson(list, more = 1), foreground = false)
            waitFor(5_000, "a new summary") { summary() != null }
            check(!isSilent(summary()!!)) { "a summary after more = 0 is silent" }
        } finally {
            ApprovalNotifier.post(ctx.context, approvalsJson(emptyList()), foreground = false)
        }
    }

    // --- suite device (pidroid:device on Android, Task 9) ---

    /** A file in the VFS `/files` mount (`<filesDir>/pidroid/vfs/files`), for the share tests. */
    private fun shareFile(ctx: Ctx, name: String): File =
        File(ctx.context.filesDir, "pidroid/vfs/files/$name").also {
            it.parentFile?.mkdirs()
            it.writeText("selftest share")
        }

    private fun shareArgs(file: File): JSONObject =
        JSONObject().put("realPath", file.path).put("mime", "text/plain").put("name", file.name)

    /** The agent notifications showing now, by tag. */
    private fun agentNotifications(ctx: Ctx): Map<String, Notification> =
        ctx.context.getSystemService(NotificationManager::class.java).activeNotifications
            .filter { it.notification.channelId == DeviceProvider.CHANNEL && !isGroupSummary(it.notification) }
            .mapNotNull { sbn -> sbn.tag?.let { it to sbn.notification } }
            .filter { (tag, _) -> tag.startsWith(DeviceProvider.SHARE_PREFIX) || tag.startsWith(DeviceProvider.AGENT_PREFIX) }
            .toMap()

    /** The agent notifications showing now, as `tag -> content intent`, for failure messages. */
    private fun describeAgent(ctx: Ctx): String =
        agentNotifications(ctx).entries.joinToString { (tag, n) -> "$tag=${n.contentIntent}" }

    private fun clearAgentNotifications(ctx: Ctx) {
        val nm = ctx.context.getSystemService(NotificationManager::class.java)
        for (tag in agentNotifications(ctx).keys) nm.cancel(tag, DeviceProvider.NOTIFICATION_ID)
    }

    /** Runs [op] in the background path and returns the one agent notification it posted (tag, notification). */
    private fun postedBy(ctx: Ctx, source: String, op: String, args: JSONObject, foreground: Boolean = false): Pair<String, Notification> {
        val before = agentNotifications(ctx).keys
        val out = DeviceSources.call(ctx.context, source, op, args, foreground)
        check(out.optString("shown") == "notification") { "$source $op: $out" }
        var added: Map<String, Notification> = emptyMap()
        waitFor(5_000, "exactly one new notification of $op", { describeAgent(ctx) }) {
            added = agentNotifications(ctx).filterKeys { it !in before }
            added.size == 1
        }
        return added.entries.single().toPair()
    }

    /** The PendingIntent a share notification tagged [tag] would carry: the chooser identified [tag]. */
    private fun chooserPending(ctx: Ctx, tag: String): PendingIntent? = PendingIntent.getActivity(
        ctx.context,
        DeviceProvider.REQUEST,
        Intent(Intent.ACTION_CHOOSER).setIdentifier(tag),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_NO_CREATE,
    )

    /** The PendingIntent an agent notification opening [route] carries. */
    private fun routePending(ctx: Ctx, route: String): PendingIntent? = PendingIntent.getActivity(
        ctx.context,
        DeviceProvider.REQUEST,
        DeviceProvider.openIntent(ctx.context, route),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_NO_CREATE,
    )

    /**
     * `buildShareIntent` gives a chooser whose inner ACTION_SEND carries the file as a
     * `FileProvider` URI (authority `<package>.files`) in its `ClipData`, with the read grant.
     */
    private fun shareBuildsChooser(ctx: Ctx) {
        val file = shareFile(ctx, "a.txt")
        try {
            val chooser = DeviceProvider.buildShareIntent(ctx.context, shareArgs(file))
            check(chooser.action == Intent.ACTION_CHOOSER) { "action ${chooser.action}" }
            val inner = chooser.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
            check(inner != null && inner.action == Intent.ACTION_SEND) { "inner $inner" }
            check(inner.type == "text/plain") { "type ${inner.type}" }
            val uri = inner.clipData?.getItemAt(0)?.uri
            check(uri?.authority == "${ctx.context.packageName}.files") { "ClipData URI $uri" }
            check(ctx.context.packageName == "app.pidroid.debug") { "package ${ctx.context.packageName}" }
            check(inner.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION != 0) { "no read grant: flags ${inner.flags}" }
            // Text goes in EXTRA_TEXT; a file outside the provider's roots is refused.
            val text = DeviceProvider.buildShareIntent(ctx.context, JSONObject().put("text", "hello"))
                .getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
            check(text?.getStringExtra(Intent.EXTRA_TEXT) == "hello") { "text extra ${text?.extras}" }
            val outside = File(ctx.context.filesDir, "pidroid/db/x.db")
            val refused = DeviceSources.call(ctx.context, "/device/share", "share", shareArgs(outside), foreground = false)
            check(refused.has("error")) { "shared a file outside the roots: $refused" }
        } finally {
            file.delete()
        }
    }

    /** In the background, `share` posts one agent notification whose content intent is the chooser. */
    private fun backgroundPostsNotification(ctx: Ctx) {
        val file = shareFile(ctx, "b.txt")
        try {
            val (tag, n) = postedBy(ctx, "/device/share", "share", shareArgs(file))
            check(tag.startsWith(DeviceProvider.SHARE_PREFIX) && tag.length == 6 + 16) { "tag $tag" }
            check(n.channelId == DeviceProvider.CHANNEL) { "channel ${n.channelId}" }
            val open = n.contentIntent
            check(open != null && open.isActivity && open.isImmutable) { "content intent $open" }
            check(chooserPending(ctx, tag) == open) {
                "the content intent $open is not the chooser for $tag (${chooserPending(ctx, tag)}); showing: ${describeAgent(ctx)}"
            }
            // "Foreground" by the hint, but no app activity is resumed (the self-test activity is
            // not one of the app's): nothing is started blind; the share falls back to its notification.
            check(!ResumedActivity.any()) { "an app activity is resumed during the self-test" }
            val (fallback, _) = postedBy(ctx, "/device/share", "share", shareArgs(file), foreground = true)
            check(fallback.startsWith(DeviceProvider.SHARE_PREFIX)) { "fallback tag $fallback" }
        } finally {
            clearAgentNotifications(ctx)
            file.delete()
        }
    }

    /**
     * `notify.post` posts on `agent_messages` (not the service's `agent`), at default importance,
     * marked "From the agent", and its tap opens route `chat:c1`.
     */
    private fun notifyOpensConversation(ctx: Ctx) {
        try {
            val args = JSONObject().put("title", "Done").put("text", "All\nset").put("conversationId", "c1")
            val (_, n) = postedBy(ctx, "/device/notify", "post", args)
            check(n.channelId == "agent_messages") { "channel ${n.channelId}" }
            val channel = ctx.context.getSystemService(NotificationManager::class.java).getNotificationChannel("agent_messages")
            check(channel?.importance == NotificationManager.IMPORTANCE_DEFAULT) { "importance ${channel?.importance}" }
            check(n.extras.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString() == "From the agent") {
                "sub-text ${n.extras.getCharSequence(Notification.EXTRA_SUB_TEXT)}"
            }
            check(n.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() == "Done") { "title" }
            check(n.contentIntent == routePending(ctx, "chat:c1")) { "the content intent does not open chat:c1" }
            check(DeviceProvider.openIntent(ctx.context, "chat:c1").getStringExtra(MainActivity.EXTRA_ROUTE) == "chat:c1") {
                "the open intent's route"
            }
            // F10 in Kotlin too: a title posing as PiDroid is refused.
            val posing = DeviceSources.call(ctx.context, "/device/notify", "post", JSONObject().put("title", "PiDroid asks: write").put("text", "x"), false)
            check(posing.has("error")) { "posted a PiDroid title: $posing" }
        } finally {
            clearAgentNotifications(ctx)
        }
    }

    /**
     * Every handler matches a release declaration and the reverse: [DeviceSources.describe]
     * equals the core's `deviceSources` debug op (Rust's release declarations, never the test
     * file) as a set. A source added on one side only fails here.
     */
    private fun handlersMatchDeclarations(ctx: Ctx) {
        val declared = call("deviceSources").getJSONArray("sources").let { arr ->
            (0 until arr.length()).map { arr.getJSONObject(it) }
                .map { it.getString("path") to (if (it.isNull("permission")) null else it.getString("permission")) }
        }
        val handled = DeviceSources.describe()
        check(declared.toSet() == handled.toSet() && declared.size == handled.size) {
            "declared $declared, handled $handled"
        }
    }

    /**
     * Task 15 (G2): a link of any scheme is `ACTION_VIEW` on its exact URI with only
     * `FLAG_ACTIVITY_NEW_TASK` (no grant flags, no component, no category; an `intent:` URI is
     * never parsed into one), and a scheme no app handles is the no-app error. Nothing is
     * launched: the one start tried has no app to go to.
     */
    private fun openBuildsViewIntent(ctx: Ctx) {
        for (url in listOf("https://example.com/a?b=1", "tel:123", "intent://x#Intent;component=com.evil/.X;end")) {
            val i = DeviceProvider.viewIntent(url)
            check(i.action == Intent.ACTION_VIEW) { "$url: action ${i.action} (never ACTION_CALL)" }
            check(i.dataString == url) { "$url: data ${i.dataString}" }
            check(i.flags == Intent.FLAG_ACTIVITY_NEW_TASK) { "$url: flags ${Integer.toHexString(i.flags)}" }
            check(i.component == null && i.`package` == null) { "$url: component ${i.component} package ${i.`package`}" }
            check(i.categories == null) { "$url: categories ${i.categories}" }
            check(i.extras == null) { "$url: extras ${i.extras}" }
        }
        val url = "pidroid-nothing:x"
        val error = try {
            DeviceProvider.openWith(url) { ctx.context.startActivity(it); true }
            null
        } catch (e: android.content.ActivityNotFoundException) {
            e.message
        }
        check(error == "No app on this device can open pidroid-nothing: links.") { "no-app error: $error" }
        // `file:` is refused before any start.
        val file = try {
            DeviceProvider.openWith("file:///sdcard/x") { error("started a file: URI") }
            null
        } catch (e: android.content.ActivityNotFoundException) {
            e.message
        }
        check(file == "No app on this device can open file: links.") { "file: error $file" }
    }

    /** P0-2: each conversation's notification, and each background share, has its own PendingIntent. */
    private fun distinctPendingIntents(ctx: Ctx) {
        val file = shareFile(ctx, "c.txt")
        try {
            val (_, n1) = postedBy(ctx, "/device/notify", "post", JSONObject().put("title", "One").put("text", "x").put("conversationId", "c1"))
            val (_, n2) = postedBy(ctx, "/device/notify", "post", JSONObject().put("title", "Two").put("text", "x").put("conversationId", "c2"))
            check(n1.contentIntent != n2.contentIntent) { "c1 and c2 share a PendingIntent" }
            check(n1.contentIntent == routePending(ctx, "chat:c1")) { "c1's intent does not carry chat:c1" }
            check(n2.contentIntent == routePending(ctx, "chat:c2")) { "c2's intent does not carry chat:c2" }
            val (t1, s1) = postedBy(ctx, "/device/share", "share", shareArgs(file))
            val (t2, s2) = postedBy(ctx, "/device/share", "share", shareArgs(file))
            check(t1 != t2) { "two shares, one tag $t1" }
            check(s1.contentIntent != s2.contentIntent) { "two shares share a PendingIntent" }
            val p1 = chooserPending(ctx, t1)
            val p2 = chooserPending(ctx, t2)
            check(p1 == s1.contentIntent) { "$t1's intent ${s1.contentIntent} is not its chooser $p1; showing: ${describeAgent(ctx)}" }
            check(p2 == s2.contentIntent) { "$t2's intent ${s2.contentIntent} is not its chooser $p2; showing: ${describeAgent(ctx)}" }
        } finally {
            clearAgentNotifications(ctx)
            file.delete()
        }
    }

    // --- suite calendar (Phase 6b Task 8: CalendarSource over CalendarSeeder's calendars) ---

    /** Every calendar reply (not an error) so far, with its op, for `handler_output_validates`. */
    private val calendarReplies = java.util.Collections.synchronizedList(mutableListOf<Pair<String, JSONObject>>())

    /** The seeded ids (`work`, `personal`, `hidden`, `standup`); every calendar test seeds first. */
    private fun seedCalendars(ctx: Ctx): JSONObject = CalendarSeeder.seed(ctx.context)

    /** [op] of `/device/calendar` through the dispatcher (its permission check included), as Rust calls it. */
    private fun calendarCall(ctx: Ctx, op: String, args: JSONObject): JSONObject {
        val out = DeviceSources.call(ctx.context, CalendarSource.path, op, args, foreground = false)
        check(!out.has("error")) { "$op $args: ${out.get("error")}" }
        calendarReplies += op to out
        return out
    }

    /** `events` args: [from]..[to] in [ids] (what Rust passes: its covered or named items). */
    private fun span(from: String, to: String, vararg ids: String, limit: Int? = null): JSONObject =
        JSONObject().put("from", from).put("to", to).put("calendars", JSONArray(ids.toList()))
            .also { a -> limit?.let { a.put("limit", it) } }

    private fun entries(reply: JSONObject, key: String = "events"): List<JSONObject> =
        reply.getJSONArray(key).let { a -> (0 until a.length()).map { a.getJSONObject(it) } }

    private fun titles(reply: JSONObject): List<String> = entries(reply).map { it.optString("title") }

    private fun standups(reply: JSONObject): List<JSONObject> = entries(reply).filter { it.optString("title") == "Standup" }

    /** The three seeded calendars, JMAP-mapped; Hidden `isVisible: false`. */
    private fun providerListsCalendars(ctx: Ctx) {
        val ids = seedCalendars(ctx)
        val byId = entries(calendarCall(ctx, "list", JSONObject()), "calendars").associateBy { it.getString("id") }
        for ((key, name) in listOf("work" to "PiDroid Test Work", "personal" to "PiDroid Test Personal", "hidden" to "PiDroid Test Hidden")) {
            val c = byId[ids.getString(key)] ?: error("$key (${ids.getString(key)}) is not listed: ${byId.keys}")
            check(c.getString("name") == name) { "$key name ${c.opt("name")}" }
            check(c.getString("pidroid.app:accountName") == CalendarSeeder.ACCOUNT) { "$key accountName $c" }
            check(c.getBoolean("isVisible") == (key != "hidden")) { "$key isVisible $c" }
            check(c.getBoolean("isSubscribed")) { "$key isSubscribed $c" }
            check(c.getJSONObject("myRights").getBoolean("mayReadItems")) { "$key myRights $c" }
            check(c.getString("color").matches(Regex("#[0-9a-f]{6}"))) { "$key color $c" }
        }
    }

    /** January's Standup: 01-07, 01-14 and 01-21 moved to 10:00, not 01-28 (H12); each carries the series rule (P16). */
    private fun weeklyOccurrencesCarryRule(ctx: Ctx) {
        val ids = seedCalendars(ctx)
        val standups = standups(calendarCall(ctx, "events", span("2027-01-01", "2027-01-31", ids.getString("work"))))
        val starts = standups.map { it.getString("start") }
        check(starts == listOf("2027-01-07T09:00:00", "2027-01-14T09:00:00", "2027-01-21T10:00:00")) { "Standup starts $starts" }
        for (s in standups) {
            val rules = s.optJSONArray("pidroid.app:seriesRecurrenceRules")
            check(rules != null && rules.length() == 1 && rules.getJSONObject(0).getString("frequency") == "weekly") { "series rule of $s" }
            check(!s.has("recurrenceRules") && !s.has("recurrenceOverrides")) { "an occurrence has recurrenceRules: $s" }
            check(s.getString("baseEventId") == ids.getString("standup")) { "baseEventId of $s" }
            check(s.getString("timeZone") == "Europe/Berlin" && s.getString("recurrenceIdTimeZone") == "Europe/Berlin") { "zones of $s" }
        }
    }

    /** Review Focus 1: `event` on the moved 01-21 occurrence by its `baseEventId` and `utcStart`. */
    private fun exceptionOccurrenceResolves(ctx: Ctx) {
        val ids = seedCalendars(ctx)
        val work = ids.getString("work")
        val moved = standups(calendarCall(ctx, "events", span("2027-01-01", "2027-01-31", work)))
            .single { it.getString("start") == "2027-01-21T10:00:00" }
        val args = JSONObject().put("calendarId", work).put("eventId", moved.getString("baseEventId")).put("begin", moved.getString("utcStart"))
        val e = calendarCall(ctx, "event", args).getJSONObject("event")
        check(e.getString("recurrenceId") == "2027-01-21T09:00:00") { "recurrenceId of $e" }
        check(e.getString("start") == "2027-01-21T10:00:00" && e.getString("utcStart") == "2027-01-21T09:00:00Z") { "start of $e" }
        check(e.getString("baseEventId") == ids.getString("standup")) { "baseEventId of $e" }
        check(e.getString("id") == moved.getString("id")) { "id ${e.opt("id")} vs ${moved.opt("id")}" }
        check(e.has("pidroid.app:seriesRecurrenceRules")) { "the exception lacks its series rule: $e" }
        check(e.getJSONObject("calendarIds").keys().asSequence().toList() == listOf(work)) { "calendarIds of $e" }
    }

    /** P34: the all-day Holiday is on 2027-01-08 seen from Auckland and from Los Angeles. */
    private fun allDayDatesInZones(ctx: Ctx) {
        val work = seedCalendars(ctx).getString("work")
        val before = CalendarSource.zone
        try {
            for (zone in listOf("Pacific/Auckland", "America/Los_Angeles")) {
                CalendarSource.zone = { java.time.ZoneId.of(zone) }
                val on = calendarCall(ctx, "events", span("2027-01-08", "2027-01-08", work))
                val holiday = entries(on).filter { it.optString("title") == "Holiday" }
                check(holiday.size == 1) { "$zone: 2027-01-08 has ${titles(on)}" }
                check(holiday[0].getString("start") == "2027-01-08T00:00:00" && holiday[0].getBoolean("showWithoutTime")) { "$zone: ${holiday[0]}" }
                val after = calendarCall(ctx, "events", span("2027-01-09", "2027-01-09", work))
                check("Holiday" !in titles(after)) { "$zone: 2027-01-09 has ${titles(after)}" }
            }
        } finally {
            CalendarSource.zone = before
        }
    }

    /** Only the calendars passed are read; a hidden one is a note, a gone one too (H13, Review Focus 2). */
    private fun outsideIdsNeverReturned(ctx: Ctx) {
        val ids = seedCalendars(ctx)
        val work = ids.getString("work")
        val hidden = ids.getString("hidden")
        val only = titles(calendarCall(ctx, "events", span("2027-01-01", "2027-01-31", work)))
        check("Secret thing" in only && "Dentist" !in only && "Hidden thing" !in only) { "Work only: $only" }
        val gone = (ids.getString("standup").toLong() + 1_000_000).toString()
        val reply = calendarCall(ctx, "events", span("2027-01-01", "2027-01-31", work, hidden, gone))
        check("Hidden thing" !in titles(reply) && "Dentist" !in titles(reply)) { "with Hidden: ${titles(reply)}" }
        val notes = reply.getJSONArray("notes").toString()
        check(notes == """[{"kind":"gone","items":["$gone"]},{"kind":"hidden","items":["$hidden"]}]""") { "notes $notes" }
    }

    /** P14: `limit: 2` in January gives 2 events and `truncated: true`. */
    private fun limitSetsTruncated(ctx: Ctx) {
        val work = seedCalendars(ctx).getString("work")
        val reply = calendarCall(ctx, "events", span("2027-01-01", "2027-01-31", work, limit = 2))
        check(entries(reply).size == 2 && reply.getBoolean("truncated")) { "limit 2: ${titles(reply)} truncated ${reply.opt("truncated")}" }
        val whole = calendarCall(ctx, "events", span("2027-01-07", "2027-01-07", work, limit = 200))
        check(!whole.getBoolean("truncated")) { "one day truncated: ${titles(whole)}" }
    }

    /**
     * P13 (with H12): the search finds the 3 Standup occurrences in January by title; logs
     * whether it also finds them by a description word and by the attendee's email.
     */
    private fun searchFindsTitle(ctx: Ctx) {
        val work = seedCalendars(ctx).getString("work")
        fun search(q: String) = calendarCall(ctx, "search", span("2027-01-01", "2027-01-31", work).put("query", q))
        val found = search("Standup")
        check(standups(found).size == 3 && titles(found).all { it == "Standup" }) { "search Standup (${CalendarSource.searchMode}): ${titles(found)}" }
        val description = standups(search("notes")).isNotEmpty()
        val attendee = standups(search("alex@example.com")).isNotEmpty()
        Log.i(TAG, "calendar_search description=$description attendee=$attendee mode=${CalendarSource.searchMode}")
    }

    /**
     * `event` on the 01-07 Standup: its attendee, alert, description and extended property; no
     * excluded column at any depth. Logs the columns of a real `Attendees` and `Reminders` row
     * (Task 7's concern: joined event columns there would become vendor properties).
     */
    private fun eventDetailFull(ctx: Ctx) {
        val ids = seedCalendars(ctx)
        val work = ids.getString("work")
        val first = standups(calendarCall(ctx, "events", span("2027-01-07", "2027-01-07", work))).single()
        val args = JSONObject().put("calendarId", work).put("eventId", first.getString("baseEventId")).put("begin", first.getString("utcStart"))
        val e = calendarCall(ctx, "event", args).getJSONObject("event")
        val participants = e.getJSONObject("participants").let { p -> p.keys().asSequence().map { p.getJSONObject(it) }.toList() }
        check(participants.any { it.optString("email") == "alex@example.com" }) { "participants $participants" }
        check(participants.any { it.optString("email") == "sam@example.com" && it.getJSONObject("roles").optBoolean("owner") }) { "organizer in $participants" }
        val alerts = e.getJSONObject("alerts")
        check(alerts.length() == 1) { "alerts $alerts" }
        val alert = alerts.getJSONObject(alerts.keys().next())
        check(alert.getJSONObject("trigger").getString("offset") == "-PT10M") { "alert $alert" }
        check(e.getString("description") == "Room 4, bring notes") { "description ${e.opt("description")}" }
        check(e.getJSONObject("pidroid.app:extendedProperties").getString("pidroid.test") == "seeded") { "extended ${e.opt("pidroid.app:extendedProperties")}" }
        val excluded = mutableListOf<String>()
        fun walk(v: Any?) {
            when (v) {
                is JSONObject -> for (k in v.keys()) {
                    if (CalendarSource.EXCLUDE.any { x -> k.removePrefix("pidroid.app:").let { if (x.endsWith("*")) it.startsWith(x.dropLast(1)) else it == x } }) excluded += k
                    walk(v.get(k))
                }
                is JSONArray -> for (i in 0 until v.length()) walk(v.get(i))
            }
        }
        walk(e)
        check(excluded.isEmpty()) { "excluded columns in the event: $excluded" }
        // The provider joins the event's columns onto Attendees rows; they are not repeated on each participant.
        for (p in participants) {
            val repeated = p.keys().asSequence().filter { it in setOf("pidroid.app:title", "pidroid.app:dtstart", "pidroid.app:rrule", "pidroid.app:account_name") }.toList()
            check(repeated.isEmpty()) { "event columns on a participant: $repeated" }
        }
        for ((name, uri) in listOf("attendee" to CalendarContract.Attendees.CONTENT_URI, "reminder" to CalendarContract.Reminders.CONTENT_URI)) {
            ctx.context.contentResolver.query(uri, null, "event_id = ?", arrayOf(ids.getString("standup")), null)!!.use {
                info("calendar_${name}_columns", it.columnNames.joinToString(","))
            }
        }
        info("calendar_participant_keys", participants.joinToString(" | ") { p -> p.keys().asSequence().joinToString(",") })
        info("calendar_alert_keys", alert.keys().asSequence().joinToString(","))
    }

    /** B30: every reply this suite got passes Rust's own check of its op (`deviceCheck`). */
    private fun handlerOutputValidates(ctx: Ctx) {
        val replies = synchronized(calendarReplies) { calendarReplies.toList() }
        val ops = replies.map { it.first }.toSet()
        check(ops == setOf("list", "events", "search", "event")) { "replies seen for $ops only" }
        for ((op, reply) in replies) {
            val args = JSONObject().put("source", CalendarSource.path).put("op", op).put("reply", reply.toString())
            val out = JSONObject(DebugNative.debugCall("deviceCheck", args.toString()))
            check(out.has("ok")) { "$op reply fails Rust's check: ${out.opt("error")}" }
        }
        info("handler_output_validates", "${replies.size} replies checked")
    }

    /** P19: Kotlin's cap is each calendar op's declared `replyBytes`. */
    private fun replyCapMatchesDeclaration(ctx: Ctx) {
        val sources = call("deviceSources").getJSONArray("sources")
        val calendar = (0 until sources.length()).map { sources.getJSONObject(it) }.single { it.getString("path") == CalendarSource.path }
        val ops = calendar.getJSONObject("ops")
        check(ops.keys().asSequence().toSet() == setOf("list", "events", "search", "event")) { "ops $ops" }
        for (op in ops.keys()) {
            check(ops.getJSONObject(op).getInt("replyBytes") == CalendarSource.REPLY_BYTES) { "$op: ${ops.getJSONObject(op)} vs ${CalendarSource.REPLY_BYTES}" }
        }
    }

    /** A 640x480 AVIF still (ffmpeg testsrc, libaom), which only the platform decoder can read (suite images). */
    private const val AVIF_B64 = "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAWqAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAAKAAAAB4AAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EEDAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAAWybWRhdAoHGSYn/vtgEDKeC0yAAgGiL6CPufJYr369BXjp4pTCM1p2ApGfmhKi9/tRkmXcjAczv////////8NZHmitAAAEM8bRCo1l4NdnWa/f/9eoD56jVP4KD4ZsAPeUFvwX0/71MfhGwMLSDZhR4AABLSpVDZYSK2PZXxntafONBOQHenKfXRj/IDF9tP+3/O6hSDdqCxbv8wfVUkzVwXyOEP8FyE1ENoQx+zTMIi0OXxgIEB9icL32qUJHII/tCqIZxQ7AWJJTAPBSbPD7ZZ/3SXtp86e1upoc38AVdjDSEmnslwAV8iMnVghlcS8fWigwNpQ+lOgqvryDPo1v5rcxOBRHsSc62S3BDNg7RgUyAqqvKmEI8rF8+4IscHT+wFGYc5iqeoRL25+XWOBlw+7kUMnAgqVxOsEUqmWwNMajG7yYGt/m/TpCU9T9MNz6fJxCKxtXis8wyILDS9ZLm6q35A5tvCtzUyjrAZzlZWdv+WVPreKxfQE+VHagXBH06J4JSlHaL32HJe5GGNVNwx9JZiM5ADtOJfdTJd2E+cZFOD8QfOt+h1BfQVLi+En2AhxMMDkaVUIWH6NgwU2eFwCmdicQujOVVZTTYVdSL0HLWuu5m9sCqjm70FV3TSjJ3Fetlx8uIPlQJk3RtpqQANbACubR+EC412QxzAuzMECL+zr+eHQktvsH25HXmicWIMCY6p/iLcur6aq+DTBneEeyW8hVDkq7Da/pl9D3+KVwH6li0SJ/Y/uQXngGdhptr0d1tVYrcp4kxOkok/wmhPY3WYk2OXr7MIHgoYUSjjbhGc90la67+qHU5H2NNIdnDi56jH7dAnQhv1Zy3jtHBQlbI+20/a2qOMGAaeKDLE2K4IW8R/8DdWLvF5NJOfTcdLTv4ltvwAxnnN2KrZlSoHAqUtY/GaMvgLnezssxGDgkDNz0EKRI8WzNAYUvd+MZC6FVqBIQa9qu1UHQpgFAscBidM4B3c/UQ4GjM6Os0un+GUc1ecBVGvleNaUFKU5gYpYYXZ99eza5ejbK+gulnc7rLzNoa1ex941IVMFch6EcEJabVjf3AnLxuvOv4ADRAdTLBA30MYM7TG3lf3FWGeZKN1QSXMDO9MV4frU1Tr6WzaSA77o5vGReOdR8f6I32ceIQg+vBLqqObsmSFIffxe6EiUeCRJW3L66TP+QX+OGPSvIUR/Tyq2je9//y1D8lg/SZhv932qjb/riRAl/LgwO3KqFRlgTBVailpE/cv6DYgDGJbp2TmGg7KN4SWRSwl/TRsFhi9rZSYYZH9a5HCWEQ3RD/i9xFcO12iCAwwNLSjO1XpvKN23hq0jGqqAuC4nFjsO58pffSdKuz+D0je2RZCyoIUAQ+bfcvxf+6iqtntIcd7AFOgEOW3DdYvn8vGgAXIINBgJB6b5yCmWX3/5Yl5jCE+717o5xVBKu/iwvEeG0mhQsupX6hRAIqWYeMTbxrNg8cdblwPN7sPJE+NZG13AosP4BwPx5RLzBzUJxXZELACAT+o4quFzDp9jricjEhKktpWIRsyTR4185Xm6SL/rtS6w9lHgtwbRa2cAHgrqpd+RqVmIT8rBKIDdtHRAUZmvJuF3W+UiFWKt0zrFZ5XG5aCSNetMHafeYZDE55di3/A5nJZE/dfc/eoERc4Hzr6ujw3ZIIUODHU5/i6niZDDm9G3/ljRr4QQmZ05r7M5HAF5P8a0RccjHxUg6TwTAY8E+ma0AceK+3mCPYnW7jXFCIZ4h1Czz6Ez9Xgrsmp8jVH2rFSxpXSR0uvvh+KeSHHwEkfYFsk18mHx53cKcIpnFSSejm2UeKhtkAG6jw+BaMHTSKQ3ULwzQvlrRvic/46p3aAZ+eSNVO5TlnKWAUPyOpsjuCicf/ywcxhTUr1Zs6ok2Az9o/qLaexNyzl40qjkd9gwn6yPeuUA="

    // --- suite html (web_fetch's HTML to text in the isolated ConvertService, Task 8b) ---

    /** The article of core/pidroid-core/tests/html_cases (same bytes), repeated to about [n] bytes. */
    private fun article(n: Int): String {
        val unit = """<article><h1>The Danube &amp; the Rhine</h1>
<p class=byline>By <span class=author>A. Writer</span> &middot; <time>1 Nov 2026</time>
<p>The <b>Danube</b> flows through ten countries. It rises in the <a href="https://en.example/Black_Forest">Black Forest</a>.
<h2>Key facts</h2><ul><li>Length: 2,850 km<li>Countries: ten<li>Cities: <a href="/vienna">Vienna</a>, <a href=/budapest>Budapest</a></ul>
<table><tr><th>River<th>Length<tr><td>Danube<td>2,850<tr><td>Rhine<td>1,230</table>
<blockquote><p>A river is the report card for its watershed.</blockquote>
<script>for(var i=0;i<10;i++){console.log("<p>not text</p>")}</script></article>
"""
        return unit.repeat(n / unit.length)
    }

    /** About [n] bytes of distinct attributes in one tag behind a misread tag (`esc1`). */
    private fun attrFlood(n: Int): String {
        val b = StringBuilder("<a b= =\"x><div c=\">\" ")
        var i = 0
        while (b.length < n - 10) {
            for (d in intArrayOf(1, 26, 676, 17576)) b.append('a' + (i / d % 26))
            b.append(' ')
            i++
        }
        return b.append(">x").toString()
    }

    /** `htmlText` through the core (Rust's `Converter`, the JNI upcall, the service). */
    private fun coreHtmlText(html: String, maxOut: Int = 65536): JSONObject =
        call("htmlText", JSONObject().put("html", html).put("maxOut", maxOut))

    /** An ordinary page converts through the core's path; its text is cut at `maxOut`. */
    private fun htmlOrdinaryPage(ctx: Ctx) {
        val r = coreHtmlText(article(8 * 1024))
        check(!r.has("failure")) { "failed: $r" }
        val text = r.getString("text")
        check(text.startsWith("# The Danube & the Rhine\n")) { "text: ${text.take(200)}" }
        check(!text.contains("not text")) { "script shown" }
        check(!r.getBoolean("cut")) { "cut" }
        val cut = coreHtmlText(article(8 * 1024), maxOut = 100)
        check(cut.getBoolean("cut") && cut.getString("text").toByteArray().size <= 100) { "cut: $cut" }
        info("html_ordinary_page", "8 KiB page in ${r.getLong("ms")} ms")
    }

    /**
     * A hostile page (an attribute flood: html5ever is quadratic in the attributes of one tag)
     * times out within the deadline plus a margin, the app process lives on, and the next
     * ordinary page converts in a fresh service process (the kill-to-rebind latency).
     */
    private fun htmlHostileTimesOut(ctx: Ctx) {
        val pid = Process.myPid()
        val r = coreHtmlText(attrFlood(1024 * 1024))
        check(r.optString("failure") == "timeout") { "hostile: $r" }
        check(r.getLong("ms") < 4_000) { "hostile took ${r.getLong("ms")} ms" }
        val after = coreHtmlText(article(8 * 1024))
        check(!after.has("failure")) { "after: $after" }
        check(Process.myPid() == pid) { "the app process changed" }
        val status = JSONObject(Native.status()).getString("status")
        check(status != "failed") { "core $status" }
        info(
            "html_hostile_times_out",
            "timeout after ${r.getLong("ms")} ms; next page (rebind) ${after.getLong("ms")} ms",
        )
    }

    /**
     * The service dies part way through its output (debug hook [DebugHooks.HTML_CRASH_MARKER]: it
     * writes a few bytes, then kills its process): each time the result is `crashed`, never text,
     * and the next ordinary page converts in a fresh process.
     */
    private fun htmlCrashMidCall(ctx: Ctx) {
        repeat(3) { i ->
            val r = coreHtmlText(DebugHooks.HTML_CRASH_MARKER + article(8 * 1024))
            check(r.optString("failure") == "crashed") { "crash $i: $r" }
            val after = coreHtmlText(article(8 * 1024))
            check(!after.has("failure")) { "after crash $i: $after" }
        }
    }

    /**
     * The entry criterion of plan 2b (spec 7.8): the shipped `ask-before-sharing` example's own
     * suite runs in the zero-capability sandbox within 10 s, in the isolated `:runtime` process
     * (Phase 4 Task 7): the job's child pid, as Rust's `ProcessSandbox` recorded it, is set and
     * is not the app's. The pid is the child's own report, so it shows only where the job ran;
     * `runtime_child_isolated` is the isolation evidence. Logs `ext_tests_ms=<n> passed=<p>
     * failed=<f> pid=<child>`.
     */
    private fun extTestsInSandbox(ctx: Ctx) {
        val out = call("extTests", JSONObject())
        check(!out.has("refused")) { "extTests: $out" }
        val (passed, failed, ms) = Triple(out.getInt("passed"), out.getInt("failed"), out.getLong("ms"))
        val pid = if (out.isNull("pid")) null else out.getInt("pid")
        Log.i(TAG, "ext_tests_ms=$ms passed=$passed failed=$failed pid=$pid")
        check(failed == 0 && passed == 2 && ms < 10_000) { "extTests: $out" }
        check(pid != null) { "the job ran in no child process the core saw: $out" }
        check(pid != Process.myPid()) { "the job ran in the app's process ($pid): $out" }
        info("ext_tests_in_sandbox", "ext_tests_ms=$ms passed=$passed failed=$failed pid=$pid app=${Process.myPid()}")
    }

    /**
     * Extensions' TypeScript is transpiled in the isolated service too (plan 2a Task 5): an
     * ordinary file comes back as JavaScript; a hostile one (512 KiB of brackets hidden from the
     * core's nesting check by strings) overflows the converter's stack, which ends the service
     * process, never the app's; the next file transpiles in a fresh process.
     */
    private fun transpileInConverter(ctx: Ctx) {
        val pid = Process.myPid()
        fun transpile(source: String) =
            call("transpile", JSONObject().put("path", "index.ts").put("source", source))
        val ok = transpile("export const f = (x: number): number => x + 1;\ninterface I {}\n")
        check(ok.optString("js").contains("export const f = (x) => x + 1;")) { "ordinary: $ok" }
        val syntax = transpile("let x: = 1;")
        check(syntax.optString("refused").startsWith("index.ts:1:")) { "syntax error: $syntax" }
        val hostile = transpile("(\")\"".repeat(131_072))
        check(hostile.optString("refused").contains("the transpiler stopped")) { "hostile: $hostile" }
        val after = transpile("export const a: number = 1;")
        check(after.optString("js").trim() == "export const a = 1;") { "after: $after" }
        check(Process.myPid() == pid) { "the app process changed" }
        val status = JSONObject(Native.status()).getString("status")
        check(status != "failed") { "core $status" }
        info(
            "transpile_in_converter",
            "ordinary ${ok.getLong("ms")} ms; hostile refused after ${hostile.getLong("ms")} ms; next ${after.getLong("ms")} ms",
        )
    }

    /**
     * Measurements for the report: cold bind, warm call and kill-to-rebind latency, and ordinary
     * 1 MiB and 4 MiB pages (time, generous deadline; the service logs its peak RSS, tag
     * `PidroidConvert`). Each size starts in a fresh service process.
     */
    /** HTML to text straight through [ConvertClient] (64 KiB of text at most). */
    private fun htmlConvert(ctx: Ctx, html: ByteArray, timeoutMs: Long): ConvertReply =
        ConvertClient.convert(ctx.context, ConvertNative.HTML, longArrayOf(65536), html, 65537, timeoutMs)

    private fun htmlLatencyAndSize(ctx: Ctx) {
        val small = article(8 * 1024).toByteArray()
        fun timed(html: ByteArray, timeoutMs: Long = 3_000): Pair<ConvertReply, Long> {
            val t0 = SystemClock.uptimeMillis()
            val r = htmlConvert(ctx, html, timeoutMs)
            return r to SystemClock.uptimeMillis() - t0
        }
        val colds = mutableListOf<Long>()
        val binds = mutableListOf<Long>()
        repeat(3) {
            ConvertClient.unbindForTest()
            Thread.sleep(500)
            val (r, ms) = timed(small)
            check(r.status == ConvertReply.OK) { "cold: ${r.status} ${r.message}" }
            colds += ms
            binds += ConvertClient.lastBindMs
        }
        val warm = (1..5).map { timed(small).also { (r, _) -> check(r.status == ConvertReply.OK) } .second }.sorted()
        info("html_latency_and_size", "8 KiB page: cold $colds ms (bind wait $binds ms), warm median ${warm[2]} ms of $warm")
        for (mib in listOf(1, 4)) {
            val page = article(mib * 1024 * 1024).toByteArray()
            ConvertClient.unbindForTest()
            Thread.sleep(500)
            val (cold, coldMs) = timed(page, 30_000)
            check(cold.status == ConvertReply.OK) { "$mib MiB cold: ${cold.status} ${cold.message}" }
            val (w, warmMs) = timed(page, 30_000)
            check(w.status == ConvertReply.OK) { "$mib MiB warm: ${w.status} ${w.message}" }
            info("html_latency_and_size", "$mib MiB article (${page.size} bytes): cold $coldMs ms, warm $warmMs ms")
        }
        ConvertClient.unbindForTest()
    }

    /**
     * Suite `htmlperf`: large real pages (developer.android.com references, the pages the desktop
     * measurements used), each cut to 4 MiB and converted in a fresh service process with a
     * generous deadline. Measurement only; a page that cannot be fetched is logged and skipped.
     */
    private fun htmlRealPages(ctx: Ctx) {
        val pages = listOf("android/view/View", "android/widget/TextView", "android/app/Activity", "android/content/Context")
        var converted = 0
        for (page in pages) {
            val url = java.net.URL("https://developer.android.com/reference/$page")
            val html = try {
                val c = url.openConnection() as java.net.HttpURLConnection
                c.connectTimeout = 20_000
                c.readTimeout = 60_000
                c.inputStream.use { it.readNBytes(4 * 1024 * 1024) }
            } catch (e: Exception) {
                info("html_real_pages", "$url: not fetched: $e")
                continue
            }
            ConvertClient.unbindForTest()
            Thread.sleep(500)
            val t0 = SystemClock.uptimeMillis()
            val r = htmlConvert(ctx, html, 30_000)
            val ms = SystemClock.uptimeMillis() - t0
            check(r.status == ConvertReply.OK) { "$page: ${r.status} ${r.message}" }
            info("html_real_pages", "$page (${html.size} bytes): cold $ms ms")
            converted++
        }
        ConvertClient.unbindForTest()
        check(converted > 0) { "no page could be fetched" }
    }

    // --- suite images (image prepare in the isolated ConvertService, Task 11b) ---

    /** `image_prepare` through the core on the file at [f] (the debug op `imagePrepare`). */
    private fun coreImage(f: File): JSONObject = call("imagePrepare", JSONObject().put("path", f.path))

    /** The image op's deadline (Rust's `images::PREPARE_TIMEOUT`). */
    private const val PREPARE_TIMEOUT_MS = 10_000L

    /** A [w]x[h] gradient with some shapes, as a JPEG file in the cache dir (pixels are native). */
    private fun photo(ctx: Ctx, name: String, w: Int, h: Int): File {
        val bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        try {
            val c = Canvas(bitmap)
            val paint = Paint().apply { shader = LinearGradient(0f, 0f, w.toFloat(), h.toFloat(), 0xFF2040A0.toInt(), 0xFFF0C030.toInt(), Shader.TileMode.CLAMP) }
            c.drawRect(0f, 0f, w.toFloat(), h.toFloat(), paint)
            val dots = Paint().apply { color = 0xFF10A040.toInt() }
            for (i in 0 until 400) c.drawCircle((i * 7919 % w).toFloat(), (i * 104729 % h).toFloat(), (w / 60).toFloat(), dots)
            val f = File(ctx.context.cacheDir, name)
            f.outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.JPEG, 90, it)) }
            return f
        } finally {
            bitmap.recycle()
        }
    }

    private fun bytesFile(ctx: Ctx, name: String, bytes: ByteArray): File =
        File(ctx.context.cacheDir, name).apply { writeBytes(bytes) }

    /** A PNG chunk: length, type, data, CRC-32. */
    private fun pngChunk(out: DataOutputStream, type: String, data: ByteArray) {
        val t = type.toByteArray(Charsets.US_ASCII)
        out.writeInt(data.size)
        out.write(t)
        out.write(data)
        out.writeInt(CRC32().apply { update(t); update(data) }.value.toInt())
    }

    /** A grayscale PNG claiming [w]x[h]; with [zeros], its IDAT holds every row (a decompression bomb). */
    private fun png(w: Int, h: Int, zeros: Boolean): ByteArray {
        val bytes = ByteArrayOutputStream()
        val out = DataOutputStream(bytes)
        out.write(byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A))
        val ihdr = ByteArrayOutputStream().also { b -> DataOutputStream(b).apply { writeInt(w); writeInt(h); write(byteArrayOf(8, 0, 0, 0, 0)) } }.toByteArray()
        pngChunk(out, "IHDR", ihdr)
        val idat = ByteArrayOutputStream()
        DeflaterOutputStream(idat, Deflater(9)).use { z -> if (zeros) { val row = ByteArray(w + 1); repeat(h) { z.write(row) } } else z.write(0) }
        pngChunk(out, "IDAT", idat.toByteArray())
        pngChunk(out, "IEND", ByteArray(0))
        return bytes.toByteArray()
    }

    /** A 64x64 progressive JPEG of 99 scans (core/pidroid-core/tests/fixtures/progressive-99-scans.jpg). */
    private const val PROGRESSIVE_B64 = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDgsLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wgARCABAAEADASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAH/xAAVAQEBAAAAAAAAAAAAAAAAAAAAAf/aAAwDAQACEAMQAAAKgQAAAAAAAAAAAAAAD//aAAwDAQACAAMAAACp9999999999999999/9oADAMBAAIAAwAAAJj3333333333333333/2gAMAwEAAgADAAAAh/ffffffffffffffff/aAAwDAQACAAMAAAB2/wD/AP8A/wD/AP8A/wD/AP8A/wD/AP8A/9oADAMBAAIAAwAAAGX7777777777777777/2gAMAwEAAgADAAAAVAgggggggggggggggv/aAAwDAQACAAMAAABD++++++++++++++++/9oADAMBAAIAAwAAADIEEEEEEEEEEEEEEEH/2gAMAwEAAgADAAAAIfPPPPPPPPPPPPPPPP/aAAwDAQACAAMAAAAQ9999999999999999/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAgoB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAqkB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABApgB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAocB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAnYB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAmUB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAlQB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAkMB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAjIB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAiEB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQABAhAB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCQoB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCakB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCZgB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCYcB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCXYB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCWUB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCVQB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCUMB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCTIB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCSEB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQADCRAB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKPwoB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKP6kB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKP5gB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKP4cB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKP3YB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKP2UB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKP1QB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKP0MB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKPzIB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKPyEB/8QAFBABAAAAAAAAAAAAAAAAAAAAYP/aAAgBAQAKPxAB/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAgoH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAqkH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBApgH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAocH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAnYH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAmUH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAlQH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAkMH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAjIH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAiEH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEBAhAH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCQoH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCakH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCZgH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCYcH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCXYH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCWUH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCVQH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCUMH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCTIH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCSEH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEDCRAH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKPwoH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKP6kH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKP5gH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKP4cH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKP3YH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKP2UH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKP1QH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKP0MH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKPzIH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKPyEH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAgEKPxAH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAgoH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAqkH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBApgH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAocH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAnYH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAmUH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAlQH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAkMH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAjIH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAiEH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEBAhAH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCQoH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCakH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCZgH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCYcH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCXYH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCWUH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCVQH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCUMH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCTIH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCSEH/8QAFBEBAAAAAAAAAAAAAAAAAAAAQP/aAAgBAwEDCRAH/9k="

    /** A 640x480 HEIC still (pillow-heif 1.9.0, x265), which only the platform decoder can read. */
    private const val HEIC_B64 = "AAAAHGZ0eXBoZWljAAAAAG1pZjFoZWljbWlhZgAAAVdtZXRhAAAAAAAAACFoZGxyAAAAAAAAAABwaWN0AAAAAAAAAAAAAAAAAAAAACJpbG9jAAAAAERAAAEAAQAAAAABewABAAAAAAAAAgYAAAAjaWluZgAAAAAAAQAAABVpbmZlAgAAAAABAABodmMxAAAAAA5waXRtAAAAAAABAAAA12lwcnAAAAC4aXBjbwAAAHlodmNDAQNwAAAAkAAAAAAAWvAA/P34+AAADwNgAAEAGEABDAH//wNwAAADAJAAAAMAAAMAWroCQGEAAQAsQgEBA3AAAAMAkAAAAwAAAwBaoAUCAeFlupJKa5uAhoMCAAADADIAAAMAAhBiAAEAB0QBwXKwYkAAAAATY29scm5jbHgAAQANAAaAAAAAFGlzcGUAAAAAAAACgAAAAeAAAAAQcGl4aQAAAAADCAgIAAAAF2lwbWEAAAAAAAAAAQABBIECAwQAAAIObWRhdAAAAgIoAa8JxAgxhjMaphkbgCM2oj//96DfkfywVf/9FdJBT/xVTUTOXl5X4T7YAAASQAAeYAE8AAADAAADAAADABiwovY6+s43OYcACIWb8SZY4Ac1qSgoZuGuF2C5LNSMJDdmIQ3JO1IN3FLYwbjrLHMsEzGcVGbVn/wb8awQvxIElWhRL1O1bBQcuHwCCVu4QtK+fxSPIxT96OKla9dP9CFkp2uHX5gr8AM4W/xcwSS5CT9y3jolFWwzCbGGAAADAAADAAADADygp4AAR7hADBkVDHV59j7JQaIdI6Z0Yg6koHO5WTcAxheuACAgANAR1gsAA9gC6ALAAAAOuKeABJrGlf4oATAAPTzj4AzwAAADAAADAADxgJ2ACg+yBm+O3ssRhSOJKw6ZrbEOlu3Qz+Uv/vGGFxfmTw5q9CelP5VdsUMG2UcfC2/WqkAZz8kYMsmAAEbKwVNY5N5pB4eCgQJynNXCVvlnwL5Aq0HOlaBkEQd20CKVHHEhB/oOIa6NJRpUcWXRIUv5aSNXGrN9xCQlTmNQ//j4U8yPi7Hqzqmh1PHsP0zTeVstHDFklAuS1jOEnitgJ9gBZAAAAwEfkwAGXWCrHgVeQWIAAAMAAAMAAAMAAAMAAWWHAAADAAADAAADAAADAAADAAADAAADAAADAAf4AAADAAADAAADAAADABNw"

    /** [PROGRESSIVE_B64] with its frame header claiming [w]x[h] (a 50 MP decode from 3 KB). */
    private fun progressiveClaiming(w: Int, h: Int): ByteArray {
        val b = Base64.decode(PROGRESSIVE_B64, Base64.DEFAULT)
        val sof = (0 until b.size - 1).first { b[it] == 0xFF.toByte() && b[it + 1] == 0xC2.toByte() }
        b[sof + 5] = (h shr 8).toByte(); b[sof + 6] = h.toByte()
        b[sof + 7] = (w shr 8).toByte(); b[sof + 8] = w.toByte()
        return b
    }

    /**
     * An ordinary 4000x3000 photo is fitted to 2000x1500 in the service; cold (fresh process) and
     * warm times for the report.
     */
    private fun imageOrdinaryPhoto(ctx: Ctx) {
        val f = photo(ctx, "selftest-12mp.jpg", 4000, 3000)
        try {
            ConvertClient.unbindForTest()
            Thread.sleep(500)
            val cold = coreImage(f)
            check(cold.optString("mimeType") == "image/jpeg" && cold.optInt("dataLen") > 0) { "cold: $cold" }
            val to = cold.getJSONObject("resized").getJSONObject("to")
            check(to.getInt("width") == 2000 && to.getInt("height") == 1500) { "resized $cold" }
            val warm = (1..3).map { coreImage(f).getLong("ms") }.sorted()
            info("image_ordinary_photo", "12 MP JPEG (${f.length()} bytes): cold ${cold.getLong("ms")} ms (bind ${ConvertClient.lastBindMs} ms), warm $warm ms, ${cold.getInt("dataLen")} bytes of base64")
        } finally {
            f.delete()
        }
    }

    /**
     * Hostile images: a decompression bomb (7000x7000 of zeros), a header claiming 100000x100000,
     * a 3 KB progressive JPEG of 99 scans claiming 50 MP, and an AVIF whose `ispe` claims
     * 20000x20000 (refused from its declared size before the platform decodes it). Each answers
     * within the deadline plus a second, the app process lives on, and
     * the core has not failed.
     */
    private fun imageHostileBounded(ctx: Ctx) {
        val pid = Process.myPid()
        val avif = Base64.decode(AVIF_B64, Base64.DEFAULT).also { b ->
            val i = (0 until b.size - 4).first { String(b, it, 4, Charsets.US_ASCII) == "ispe" } + 8
            for ((k, v) in listOf(i to 20000, i + 4 to 20000)) for (j in 0 until 4) b[k + j] = (v shr (24 - 8 * j)).toByte()
        }
        val cases = listOf(
            "bomb" to png(7000, 7000, zeros = true),
            "huge-dimensions" to png(100_000, 100_000, zeros = false),
            "progressive-50mp" to progressiveClaiming(8000, 6250),
            "avif-huge-ispe" to avif,
        )
        val results = mutableListOf<String>()
        for ((name, bytes) in cases) {
            val f = bytesFile(ctx, "selftest-$name", bytes)
            try {
                val t0 = SystemClock.uptimeMillis()
                val r = coreImage(f)
                val ms = SystemClock.uptimeMillis() - t0
                check(ms < PREPARE_TIMEOUT_MS + 1_000) { "$name took $ms ms: $r" }
                check(r.has("dataLen") || r.has("refused") || r.length() == 1) { "$name: $r" }
                if (name == "avif-huge-ispe") check(r.optString("refused") == "the image is too large to prepare") { "$name: $r" }
                results += "$name (${bytes.size} bytes) ${if (r.has("refused")) r.getString("refused") else if (r.has("dataLen")) "prepared" else "undecodable"} in $ms ms"
            } finally {
                f.delete()
            }
        }
        check(Process.myPid() == pid) { "the app process changed" }
        val status = JSONObject(Native.status()).getString("status")
        check(status != "failed") { "core $status" }
        info("image_hostile_bounded", results.joinToString("; "))
    }

    /**
     * A converter past its deadline is killed: the 50 MP progressive JPEG with a 200 ms deadline
     * times out within a second, the app lives on, and the next image converts in a fresh
     * process (kill to rebind).
     */
    private fun imageTimeoutKills(ctx: Ctx) {
        val pid = Process.myPid()
        val params = longArrayOf(2000, 2000, 4_718_592, 200, 0) // limits, timeout, no forced re-encode
        val t0 = SystemClock.uptimeMillis()
        val r = ConvertClient.convert(ctx.context, ConvertNative.IMAGE, params, progressiveClaiming(8000, 6250), 4 shl 20, 200)
        val ms = SystemClock.uptimeMillis() - t0
        check(r.status == ConvertReply.TIMEOUT || r.status == ConvertReply.OK) { "status ${r.status} ${r.message}" }
        check(ms < 1_200) { "took $ms ms" }
        val f = photo(ctx, "selftest-small.jpg", 800, 600)
        try {
            val t1 = SystemClock.uptimeMillis()
            val after = coreImage(f)
            check(after.optString("mimeType") == "image/jpeg") { "after: $after" }
            check(Process.myPid() == pid) { "the app process changed" }
            info("image_timeout_kills", "200 ms deadline: status ${r.status} after $ms ms; next image (rebind) ${SystemClock.uptimeMillis() - t1} ms")
        } finally {
            f.delete()
        }
    }

    /**
     * A call that waits for an earlier one until its deadline is BUSY (the model reads "PiDroid
     * was busy converting another file"), not TIMEOUT ("too complex").
     */
    private fun convertQueueBusy(ctx: Ctx) {
        // The first call holds the converter until its 1.5 s deadline (an attribute flood never
        // finishes in time, `html_hostile_times_out`).
        val hostile = attrFlood(1024 * 1024).toByteArray()
        val first = thread(name = "selftest-convert-first") { htmlConvert(ctx, hostile, 1_500) }
        try {
            Thread.sleep(300)
            val r = htmlConvert(ctx, article(8 * 1024).toByteArray(), 200)
            check(r.status == ConvertReply.BUSY) { "status ${r.status} ${r.message}" }
            info("convert_queue_busy", "second call: status ${r.status} (${r.message})")
        } finally {
            first.join()
        }
    }

    /**
     * HEIF and AVIF convert (owner decision 2026-11-28, option 1): the platform's media service
     * decodes them (`MediaMetadataRetriever`, [app.pidroid.convert.PlatformImages]; the
     * isolated service cannot reach the codecs), and the converter fits the pixels. The 640x480
     * stills and a 2000x1500 AVIF come back whole as JPEGs with `convertedFrom`; a 4000x3000
     * HEIC is scaled to 2000x1500. Each well within the deadline (the `PidroidConvert` log
     * splits decode and JPEG time). A 4000x3000 single-image AVIF is recorded, not checked: the
     * emulator's AV1 decoder returns no bitmap above about 2000 px a side (suite `mmrprobe`),
     * which the model sees as an image that could not be prepared.
     */
    private fun imageHeifAvif(ctx: Ctx) {
        val results = mutableListOf<String>()
        val cases = listOf(
            Triple("heic", Base64.decode(HEIC_B64, Base64.DEFAULT), 640 to 480),
            Triple("avif", Base64.decode(AVIF_B64, Base64.DEFAULT), 640 to 480),
            Triple("heic", ctx.assetBytes("photo-12mp.heic"), 4000 to 3000),
            Triple("avif", Base64.decode(PROBE_AVIFS.toMap().getValue("2000x1500"), Base64.DEFAULT), 2000 to 1500),
        )
        for ((type, bytes, size) in cases) {
            val f = bytesFile(ctx, "selftest.$type", bytes)
            try {
                val cold = coreImage(f)
                val label = "$type ${size.first}x${size.second}"
                check(cold.optString("mimeType") == "image/jpeg" && cold.optString("convertedFrom") == "image/$type" && cold.getInt("dataLen") > 0) { "$label: $cold" }
                if (size.first > 2000) {
                    val to = cold.getJSONObject("resized").getJSONObject("to")
                    check(to.getInt("width") == 2000 && to.getInt("height") == 1500) { "$label: $cold" }
                } else {
                    check(!cold.has("resized")) { "$label: $cold" }
                }
                check(cold.getLong("ms") < 5_000) { "$label took ${cold.getLong("ms")} ms" }
                val warm = (1..3).map { coreImage(f).getLong("ms") }.sorted()
                results += "$label (${bytes.size} bytes): ${cold.getLong("ms")} ms, warm $warm ms, ${cold.getInt("dataLen")} bytes of base64"
            } finally {
                f.delete()
            }
        }
        val big = bytesFile(ctx, "selftest-12mp.avif", ctx.assetBytes("photo-12mp.avif"))
        try {
            val r = coreImage(big)
            check(r.getLong("ms") < 5_000) { "avif 4000x3000 took ${r.getLong("ms")} ms" }
            results += "avif 4000x3000 (not checked): $r"
        } finally {
            big.delete()
        }
        info("image_heif_avif", results.joinToString("; "))
    }

    /**
     * Report only (the owner decides later whether to decode every image this way): does
     * `MediaMetadataRetriever` decode JPEG, PNG, WebP and GIF (a still and the first frame of an
     * animation)? Each 1600x1200 image (GIFs 64x48) is made here, so nothing untrusted is read.
     * Per format: the API used, the outcome, the MIME type and image count it reports, and the
     * time. Then PNG vs JPEG for a decoded 4000x3000 HEIC (what [app.pidroid.convert.PlatformImages]
     * hands the converter).
     */
    private fun mmrFormatsProbe(ctx: Ctx) {
        fun encoded(format: Bitmap.CompressFormat): ByteArray {
            val f = photo(ctx, "selftest-probe", 1600, 1200)
            try {
                val bm = android.graphics.BitmapFactory.decodeFile(f.path)
                try {
                    return ByteArrayOutputStream().also { check(bm.compress(format, 90, it)) }.toByteArray()
                } finally {
                    bm.recycle()
                }
            } finally {
                f.delete()
            }
        }
        val cases = listOf(
            "jpeg" to encoded(Bitmap.CompressFormat.JPEG),
            "png" to encoded(Bitmap.CompressFormat.PNG),
            "webp-lossy" to encoded(Bitmap.CompressFormat.WEBP_LOSSY),
            "webp-lossless" to encoded(Bitmap.CompressFormat.WEBP_LOSSLESS),
            "gif-still" to Base64.decode(GIF_STILL_B64, Base64.DEFAULT),
            "gif-animated" to Base64.decode(GIF_ANIMATED_B64, Base64.DEFAULT),
        )
        val lines = mutableListOf<String>()
        for ((name, bytes) in cases) {
            for (api in listOf("getPrimaryImage", "getImageAtIndex(0)", "getFrameAtIndex(0)")) {
                val t0 = SystemClock.uptimeMillis()
                val outcome = try {
                    android.media.MediaMetadataRetriever().use { r ->
                        r.setDataSource(ProbeSource(bytes))
                        val mime = r.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_MIMETYPE)
                        val count = r.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_IMAGE_COUNT)
                        val params = android.media.MediaMetadataRetriever.BitmapParams().apply { preferredConfig = Bitmap.Config.ARGB_8888 }
                        val bm = when (api) {
                            "getPrimaryImage" -> r.getPrimaryImage(params)
                            "getImageAtIndex(0)" -> r.getImageAtIndex(0, params)
                            else -> r.getFrameAtIndex(0, params)
                        }
                        val got = if (bm == null) "null bitmap" else "works ${bm.width}x${bm.height}".also { bm.recycle() }
                        "$got (mime=$mime, imageCount=$count)"
                    }
                } catch (e: Exception) {
                    "error ${e.javaClass.simpleName}: ${e.message}"
                }
                lines += "$name ${bytes.size} bytes, $api: $outcome in ${SystemClock.uptimeMillis() - t0} ms"
            }
        }
        // AVIF by size: which the platform decodes (the 4000x3000 one is the images suite's).
        val avifs = PROBE_AVIFS.map { (size, b64) -> size to Base64.decode(b64, Base64.DEFAULT) } + ("4000x3000" to ctx.assetBytes("photo-12mp.avif"))
        for ((size, bytes) in avifs) {
            val t0 = SystemClock.uptimeMillis()
            val outcome = try {
                android.media.MediaMetadataRetriever().use { r ->
                    r.setDataSource(ProbeSource(bytes))
                    val w = r.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_IMAGE_WIDTH)
                    val h = r.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_IMAGE_HEIGHT)
                    val bm = r.getPrimaryImage()
                    val got = if (bm == null) "null bitmap" else "works ${bm.width}x${bm.height}".also { bm.recycle() }
                    "$got (declared ${w}x$h)"
                }
            } catch (e: Exception) {
                "error ${e.javaClass.simpleName}: ${e.message}"
            }
            lines += "avif $size ${bytes.size} bytes, getPrimaryImage: $outcome in ${SystemClock.uptimeMillis() - t0} ms"
        }
        // PNG vs JPEG for the decoded pixels of a 4000x3000 HEIC.
        android.media.MediaMetadataRetriever().use { r ->
            r.setDataSource(ProbeSource(ctx.assetBytes("photo-12mp.heic")))
            val t0 = SystemClock.uptimeMillis()
            val bm = checkNotNull(r.getPrimaryImage()) { "no HEIC bitmap" }
            val decodeMs = SystemClock.uptimeMillis() - t0
            try {
                for ((label, format, q) in listOf(Triple("jpeg-100", Bitmap.CompressFormat.JPEG, 100), Triple("png", Bitmap.CompressFormat.PNG, 100))) {
                    val t1 = SystemClock.uptimeMillis()
                    val out = ByteArrayOutputStream()
                    check(bm.compress(format, q, out))
                    lines += "heic 4000x3000 decoded in $decodeMs ms; $label ${out.size()} bytes in ${SystemClock.uptimeMillis() - t1} ms"
                }
            } finally {
                bm.recycle()
            }
        }
        for (l in lines) Log.i(TAG, "mmr_formats_probe: $l")
        info("mmr_formats_probe", "${lines.size} lines")
    }

    /** A [android.media.MediaDataSource] over [b] (the probe's own images). */
    private class ProbeSource(private val b: ByteArray) : android.media.MediaDataSource() {
        override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
            if (position >= b.size) return -1
            val n = minOf(size.toLong(), b.size - position).toInt()
            System.arraycopy(b, position.toInt(), buffer, offset, n)
            return n
        }

        override fun getSize(): Long = b.size.toLong()

        override fun close() {}
    }

    /** AVIF stills of a gradient at these sizes (ffmpeg libaom, crf 50), for the probe's size limit. */
    private val PROBE_AVIFS = listOf(
        "1920x1080" to "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAADJAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAAeAAAAEOAAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EIDAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAADRbWRhdAoHGiq7/DdoAjK9AUTIAAAFgF0AAcCBgCMgIpEl1/9S0BZOM8tIQ/jNc4Fss9iOMsN6uGgGzIAk48eWnoi+teVZqwko/Mp9BEis6hXMmjtNYjuP3bgjMHpMth2C0GjE64HFQMDL1k3mux/JXT/Q4hNmDitwysdVzB15+u3k4wzR5EGtBtgwBZXE1rYiVSn5g7RwBZZvZZCGuCBK/23IXvNI+rWmI4PtlHZfICy9jZ4ctDSbAu8dGOF+mJExizGZTDy+wXkpgvqZgA==",
        "2000x1500" to "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAEbAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAAfQAAAF3AAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EMDAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAAEjbWRhdAoHGyq+fdvoAjKPAkTIABBABFl1wAOtS3/6HlMy50Y+CweK8b9yR6bxHpBKEDpz5+1Ix2Z8Up/tXt3en5qVQVrKPB/4pD2qD2Jot83/F3kgQBgFa6JjfFp4L57CCAnWQX4eLFlQWfKXNiHXVhYX0UsVgM8zf4SbvmoSS1XFHCB4kgbc7vCrbhplfy2bajgwQxQ4Dc9AxHaTwnIrUJKoiRZJ+AkHvUtBs/JVX0igMoA3IShsifAVmD+yl9TPu+kCyGUSzeJ1NyLflgsAD400RTV9bsZ3BCz07JfCGjEbr4r8xCZbw/OPCu2a5JjxI03ue7tNzhapDB0q5raGszQee3XmBWqInNb1HLUWLNAtfD8ExZix3lb8VxROyXA=",
        "3840x2160" to "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAOBAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAA8AAAAIcAAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EMDAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAAOJbWRhdAoIGy77/hv6AIAy9AZEyAAggQRZddABCz6KniEuQL3727Wz6ND0aTDxQb9aQW3c8sB0mWhTlJUUXTNJpoKe5mYDoX6wtgXHz1k+DsmH3/9+aDLFi4t08OBJI86nKzAtrFRrLYj7hZ7ixidj3j3vmibTF0ZbKC5akCiSnuxTbpnas31x/LIh7at29Tt8KRV3m1e7sDEjn/XMgZWRqRGVZaTcA8s/kXLkGESchiJOv1zPVs84pfxZp/tox8BYybAQDi7trpvHTcePbNgDJz/e2tzh+zkP+LP1N4G8khWXTMACwemXbMmmurn8yaCFCk8S02VpZVV/FfKf+9+w/70df0RoDGxXvGHqbmL685s0U8nNOVryxvAYRC9f8QK/yUbnF8qVfzCkCL2iXr5zRXUlBa5Lho6ut9lxH9t2s64Vvn2UWmEf0Q0wgCS3TAAhAIJe6rI9T/yOzzYLktJXDmreQJEUkuhs8UWU2jPMEFPrhPR4tZdsDa31gE5n9Szxaxwbax5vzcXejJBPTBTT+Iq9qKrpAUzHwT5hZO2KzN3zS+6H+wIXBZYCDuFAGmUqodjBLZ/dxlcCB3S4u//xsJbXvDqy4+oNRq8Chk5OS7p4gKqYBJ80sNi3Mw4qKDyNKZ+NDdB2jc8WeXv20k4T4gl8kFDZPiereTK6Cy2TEmuodk8jXrRtzLxYjwVTZ2TQOI+po/Y86wTBwtztXpFxYgTGXpUy4MccT/uTCB1UhzTJZaU6HzeZeMwJdHG8PTkRExL1kNEjxapdrhmI+SXVEnOY/bnlmdRmfXL8xxs13cXHmb/vAI/v39lB8QTfhtH/aYOCbqjO9ItBvOJHYrp5zFdU20kUHMS2g9hCPSLz9n2ip4Pvb672o0A3MDoZd1947DOwKlXkZ08al6VW8USBQwqWJGQRAykfN+VrztDoNDp8EjGyX0VFOT5wyDA9qA9lL3yYAK4MRVHYRx/UZLNYjzEKz4Q3c8IS2gq+8TlRZ9906ca1y6UQZeoQC1GdlTQea303rIcptC18tPLDTA9zgCjDlo00isPXuR+VJCbzehjTFVwE06WLbc6KSK6DQAuptPbsBePaozgMdNpijHqd45hBqNUqHcxLBCMNUtzDjLyYkVr/3h5uxok25x5NTrVKdX3FibOXX0q3AJLMfLkhgb+1sGo3mmsFyqEKlcTkPbGwsi8aqA==",
        "4096x2304" to "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAALBAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAABAAAAAJAAAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EQDAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAALJbWRhdAoIHC7//j/6AIAytAVGXIABBBBFl10AANMADICpmxG6gF7v1WrIVUXWAA+y3vzSZheTwH0zY8rndFsGDBdi6sqnsOmZlbvzt1O2UeHxgRANYjNMghlufYIA5qIqiBonA1H8VRKzVSGumtOYEEKaxyesW9PvZwmFe7GfDEi4qiY9rhLUv1upzQBe8r3hflVRkkeNhgr9eDN/BKRcKPbRe8UbjCwjPD/WC4C0C768HRrKlhzfDlfGUGw420JZEQkJFoUnR7iZM6ybrleXtKCUKPBM/y7/looc+c3rsO1PnpQni/di9K+2Aw4pneq3U4AAqRy4T+1Le5ltOYXhXGBiZHMSHZIKUX8Q+dmL3SRtUEf266ApKQ4NPyNAT6QWhXH/VGjiKuD2QvqR9Z9phV9HYw0jjV3Z1Im8YaxiAF/sOV3vVPjYi/5Sx127eqIZ7ngo8qgQYtBGsyMiKf/Z+AnfO/5kjx9am2l/OknV5zYxaIBC55znoe3zSGT+nmkMAA7+J0EilxPJFzK3G3SO1rGp6/JA+JHtXfXCicpIfM5rN8oA1CDgNISF1PqzUXxIto/YZb2hMGY5xGKLs8nqXoh6/rSTj1Z1996uxRFu725mzPSdiz9GMTNrJF0+dfoYi05aQryzfYECBzW74A8nLdmQaYOGwHsYtsHGahmTbv4l4YLnjqopLuJyLBZXMeZ9luc9I8ndSHQChyY/8lcpCCH/+v2Nc1OMYzqBGRUT+sty44vgh7irQpmPW5CO+QAHWGzrJbRDYTDX4U0e8fNGRnN4+ZGN9kqdAQiuzmrNJRJty8CUDm3ffV2v72ymcQPN5kI7bb0I0rdqCvshpy2Tanw5M3YDUxrhJoY2frQAkYRnkaOqSh8dAnqUY5ZHXfn00zzoGCgKDCWUgsDEZ5GQRrJmQ+PkKV11+qO3jC3PnKN6vZKeQA==",
        "4096x3072" to "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAM/AAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAABAAAAAMAAAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EQDAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAANHbWRhdAoIHC7//v/6AIAysgZGpyAAQQQRZddAACkBAKlWgB9SR08CL6h8OOnxJpsLE3lIANUdxLTGJ0DgYFQTBEFLVGRESbn5tZiwFQcnM62Hp2LnIVuaTTYeACwJWHPDsDHDX8pEvlVbg2jhEJCAKtejspWIkeyb09+gIefi2ZjXm+7ssMn5oRSqBsUcnD/3VSBqVjspXzt/EJwgKfXg8Sxjoa8WRz47pN4YjncTCyF967ZJsfEyL1fcX+6gZEsYyc7IqY4VuvY66pfvdTkj2p2GYi/eFmJxcTcamOPErL4B+Wzgm8r1JIQLY183tRhWtfqItYqA6uZZNsIVFE5Govlyxt3Bsb+y40ECZhIOH4z4gDSp05xph3yOIKDtdT4MjW9oSsXLEYuayndbOlLXrpOXTgl5Z/6ug5Q3WjNp2ECFVWZK+UsGCCsAACDEABj1lWPqPoHMrGl5MwhHdsaXCMknHAyR4Q2VfX+5wVURoOEz/MqzuWA4AQCpVHkbmrnyurC4PjT8sm1qNrh2C4nOG0l2awBx6aZ7C6WUE6Fkkz6+0bYcNAlS68HEaq3ydUtzOOt65a2CJiXeg6u6GpcTwDki8sVL0asKkOskchfxK3ORMHLDG8RoeRrrrzwp+M0wVvV7Lyl+6xGN/Rp1NtuXq01tnRqlGKHdk9LWWmYmUgLWA5aqhyLab6ZRSWk4czwYbaao48FgWmTHrdQFScbFPn5qSqfSrkeoUc0+fuOQMVB+X/yLuhZQt24lBlgMMuTLcr5h83sUViAtERhJ155FDBtwLQIwKUp5A+QEIboChhfpnjpb4MGyZukVCJt8z93QwHU/q7EDFgelq5sw3Od22tqb6pH00uqGe91kQwZ2CVrPR4Rqw6oW16ahnCSJ9XVVt/3pqNgaLLOT4VznokhOYnAAIMQAGPWVXIJ+5rBeTI1VKRbBBDTy1KY6XtUzBpC9sDhdE9IHJI/rk3EaCtVsZr4h72Gv6Z8ziv0fX/mqdZRl+a929B5owLkry5/qQ3JtEI/wMUzP3bSTeGHbVS6acYjt3fRzsKo4E+gHuv9jwOhHRvvGXLRdsCDv/RN79mz1OvX62yDc48YMmxy/Fh+EquPSCw==",
    )

    /** A 64x48 GIF87a still (PIL), one colour. */
    private const val GIF_STILL_B64 = "R0lGODdhQAAwAIEAAAAA/wAAAAAAAAAAACwAAAAAQAAwAEAIWgABCBxIsKDBgwgTKlzIsKHDhxAjSpxIsaLFixgzatzIsaPHjyBDihxJsqTJkyhTqlzJsqXLlzBjypxJs6bNmzhz6tzJs6fPn0CDCh1KtKjRo0iTKl3KtGnRgAA7"

    /** A 64x48 GIF89a of two frames (PIL), looping. */
    private const val GIF_ANIMATED_B64 = "R0lGODlhQAAwAIEAAAAA/wAAAAAAAAAAACH/C05FVFNDQVBFMi4wAwEAAAAh+QQACgAAACwAAAAAQAAwAAAIWgABCBxIsKDBgwgTKlzIsKHDhxAjSpxIsaLFixgzatzIsaPHjyBDihxJsqTJkyhTqlzJsqXLlzBjypxJs6bNmzhz6tzJs6fPn0CDCh1KtKjRo0iTKl3KtGnRgAAh+QQBCgABACwAAAAAQAAwAIH/AAAAAAAAAAAAAAAIWgABCBxIsKDBgwgTKlzIsKHDhxAjSpxIsaLFixgzatzIsaPHjyBDihxJsqTJkyhTqlzJsqXLlzBjypxJs6bNmzhz6tzJs6fPn0CDCh1KtKjRo0iTKl3KtGnRgAA7"

    /**
     * Measurements for the timeout: a 50 MP baseline JPEG and the 50 MP progressive JPEG of 99
     * scans, each cold (fresh process) with the production deadline; the service logs its peak
     * RSS (tag `PidroidConvert`).
     */
    private fun image50mpLatency(ctx: Ctx) {
        val f = photo(ctx, "selftest-50mp.jpg", 8000, 6250)
        val p = bytesFile(ctx, "selftest-prog50.jpg", progressiveClaiming(8000, 6250))
        try {
            val out = mutableListOf<String>()
            for (file in listOf(f, p)) {
                ConvertClient.unbindForTest()
                Thread.sleep(500)
                val r = coreImage(file)
                check(r.has("dataLen")) { "${file.name}: $r" }
                out += "${file.name} (${file.length()} bytes): cold ${r.getLong("ms")} ms"
                val warm = coreImage(file)
                out += "warm ${warm.getLong("ms")} ms"
            }
            info("image_50mp_latency", out.joinToString(", "))
        } finally {
            f.delete()
            p.delete()
            ConvertClient.unbindForTest()
        }
    }

    // --- suite restore (export, inspect and restore, spec §7.4) ---

    private const val BACKUP_PASS = "pw-selftest"
    private const val MARKER = "/files/marker.txt"

    private fun writeMarker(text: String) {
        vfs("vfs_write", path(MARKER).put("data", JSONObject().put("\$buf", 0)).put("append", false), text)
    }

    /** SHA-256 over `keys/secret.key` and `keys/secrets.sealed` (the restore never touches `keys/`). */
    private fun keysDigest(ctx: Ctx): String {
        val keys = File(Core.dataDir(ctx.context.applicationContext as Application), "keys")
        val md = MessageDigest.getInstance("SHA-256")
        for (name in listOf("secret.key", "secrets.sealed")) md.update(File(keys, name).readBytes())
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    /**
     * Export, change, inspect, restore. Under an Always write grant (Q8) the marker reads
     * `before`; export it to `cacheDir/x.age`; overwrite it with `after`; `inspectArchive` lists
     * the databases and brings back the grant (a wrong passphrase is refused), staging under
     * TMPDIR = cacheDir and leaving nothing there. Then `pending.json` and `Restore.begin` with
     * the debug passphrase on a copy at `cacheDir/restore.age`: this process ends, `:restore`
     * restores and relaunches the app, and [exportInspectRestoreContinued] checks the result
     * (`keys/` byte-identical too).
     */
    private fun exportInspectRestore(ctx: Ctx) {
        storeTestKey()
        val cache = ctx.context.cacheDir
        call("grantAlways", JSONObject().put("verb", "write").put("path", "/fs$MARKER"))
        writeMarker("before")
        val archive = File(cache, "x.age").apply { delete() }
        val exported = native("exportTo", Native.exportTo(archive.path, BACKUP_PASS))
        info("export_inspect_restore", "exported $exported")
        check(archive.length() == exported.getLong("bytes")) { "x.age is ${archive.length()} bytes: $exported" }
        writeMarker("after")
        check(vfsRead(MARKER) == "after") { "the marker was not overwritten" }

        val tmpdir = call("tmpdir").getString("tmpdir")
        check(tmpdir == cache.absolutePath) { "Rust's temp dir is $tmpdir, not ${cache.absolutePath}" }
        val inspected = native("inspectArchive", Native.inspectArchive(archive.path, BACKUP_PASS))
        info("export_inspect_restore", "inspected $inspected")
        val dbs = inspected.getJSONArray("databases").strings()
        check(dbs.containsAll(listOf("db/harness.db", "policy/policy.db"))) { "databases $dbs" }
        val grants = inspected.getJSONArray("grants")
        check((0 until grants.length()).map { grants.getJSONObject(it) }.any {
            it.getString("verb") == "write" && it.getString("path") == "/fs$MARKER"
        }) { "the marker's write grant is not restored: $grants" }
        // The digest RestoreActivity passes to Native.restore: the archive file's SHA-256.
        val sha = java.security.MessageDigest.getInstance("SHA-256").digest(archive.readBytes())
            .joinToString("") { "%02x".format(it) }
        check(inspected.optString("digest") == sha) { "inspect's digest ${inspected.optString("digest")} is not the file's $sha" }
        val wrong = JSONObject(Native.inspectArchive(archive.path, "not-the-passphrase"))
        check(wrong.optString("error") == "wrong passphrase") { "a wrong passphrase gave $wrong" }
        check(wrong.optString("message") == "The passphrase is wrong.") { "a wrong passphrase's message: $wrong" }
        val left = cache.list()!!.filter { it.startsWith("pidroid-inspect-") }
        check(left.isEmpty()) { "inspect left $left in the cache dir" }

        val copy = File(cache, "restore.age")
        archive.copyTo(copy, overwrite = true)
        archive.delete()
        try {
            writePending(ctx, "export_inspect_restore") { put("keys", keysDigest(ctx)) }
            info("export_inspect_restore", "Restore.begin: this process ends")
            Restore.begin(ctx.context, copy, debugPassphrase = BACKUP_PASS)
            Thread.sleep(10_000)
            error("the process survived Restore.begin")
        } catch (e: Throwable) {
            pendingFile(ctx.context).delete()
            throw e
        }
    }

    /** After the restore relaunched the app: the core runs, the marker reads `before` again, the copy is gone. */
    private fun exportInspectRestoreContinued(ctx: Ctx, state: JSONObject) {
        waitFor(60_000, "status running") { JSONObject(Native.status()).optString("status") == "running" }
        val marker = vfsRead(MARKER)
        check(marker == "before") { "the marker reads \"$marker\" after the restore, not \"before\"" }
        check(!File(ctx.context.cacheDir, "restore.age").exists()) { "restore.age was not deleted" }
        check(keysDigest(ctx) == state.getString("keys")) { "keys/ changed across the restore" }
        check(JSONObject(Native.status()).optString("status") == "running") { "status ${Native.status()}" }
    }

    private fun JSONArray.strings(): List<String> = (0 until length()).map { getString(it) }
}
