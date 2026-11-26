package app.pidroid.debug

import android.content.Context
import android.util.Log
import app.pidroid.DebugHooks
import app.pidroid.core.Native
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/**
 * Debug build only: the in-app self-tests, run on the emulator by
 * `scripts/emulator-selftest.sh <suite>` through `pidroid-debug://selftest/<suite>`.
 *
 * Logcat tag `PidroidTest`: `PASS <name> (<ms> ms)`, `FAIL <name>: <reason>`,
 * `SKIP <name>: <reason>`, `INFO <name>: <detail>`, and last `SELFTEST DONE passed=<n> failed=<m>`.
 * Every test uses the dummy key `test-key` and the in-app mock provider; none uses a real key.
 */
object SelfTest {
    private const val TAG = "PidroidTest"
    /** The self-tests' own Keystore alias (Q1); the app's `pidroid-secrets-wrap-v1` is never touched. */
    private const val PROBE_ALIAS = "pidroid-selftest-wrap"
    /** Durable's storage suite: the cases the Linux run passes. */
    private const val STORAGE_CASES = 33

    private class Skip(reason: String) : Exception(reason)

    private class Ctx(val context: Context) {
        val scratch = File(context.cacheDir, "selftest")

        /** A fresh, empty scratch directory `name`. */
        fun freshDir(name: String): File = File(scratch, name).also {
            it.deleteRecursively()
            it.mkdirs()
        }

        fun asset(name: String): String = context.assets.open(name).use { it.readBytes().decodeToString() }
    }

    private val suites: Map<String, List<Pair<String, (Ctx) -> Unit>>> = mapOf(
        "core" to listOf(
            "keystore_roundtrip" to ::keystoreRoundtrip,
            "keystore_alias_missing" to ::keystoreAliasMissing,
            "sqlite_no_load_extension" to ::sqliteNoLoadExtension,
            "storage_conformance" to ::storageConformance,
            "env_conformance" to ::envConformance,
            "turn_against_mock" to ::turnAgainstMock,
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
            return runSuite(Ctx(context.applicationContext), suite)
        } finally {
            running.set(false)
        }
    }

    /**
     * Resumes a run that ended its own process: `filesDir/selftest/pending.json` (`{"suite"}`),
     * written by a test before it kills the process, is removed and its suite run again in the
     * background. No test in suite `core` writes one.
     */
    fun resumePending(context: Context) {
        val pending = File(context.filesDir, "selftest/pending.json")
        if (!pending.exists()) return
        val suite = try {
            JSONObject(pending.readText()).getString("suite")
        } catch (e: Exception) {
            Log.e(TAG, "FAIL resume: unreadable ${pending.path}: $e")
            null
        } finally {
            pending.delete()
        }
        if (suite != null) {
            Log.i(TAG, "INFO resume: suite $suite")
            thread(name = "selftest-resume") { run(context, suite) }
        }
    }

    private fun runSuite(ctx: Ctx, suite: String): String {
        val tests = if (suite == "all") suites.values.flatten() else suites[suite]
        var passed = 0
        var failed = 0
        if (tests == null) {
            Log.e(TAG, "FAIL $suite: unknown suite (known: all, ${suites.keys.joinToString()})")
            failed++
        } else {
            Log.i(TAG, "INFO start: suite $suite, ${tests.size} tests, core ${Native.status()}")
            for ((name, test) in tests) {
                val t0 = System.nanoTime()
                try {
                    test(ctx)
                    Log.i(TAG, "PASS $name (${(System.nanoTime() - t0) / 1_000_000} ms)")
                    passed++
                } catch (e: Skip) {
                    Log.i(TAG, "SKIP $name: ${e.message}")
                } catch (e: Throwable) {
                    Log.e(TAG, "FAIL $name: ${oneLine(e)}")
                    failed++
                }
            }
        }
        val done = "SELFTEST DONE passed=$passed failed=$failed"
        Log.i(TAG, done)
        return done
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
        val passed = out.getInt("passed")
        val failed = out.getJSONArray("failed")
        info("storage_conformance", "$passed passed, ${failed.length()} failed")
        check(failed.length() == 0) { "${failed.length()} failed: $failed" }
        check(passed == STORAGE_CASES) { "$passed passed, not $STORAGE_CASES" }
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
        DebugHooks.mockError?.let { throw IllegalStateException(it) }
        val stored = JSONObject(Native.setProviderKey("test-key"))
        check(!stored.has("error")) { "setProviderKey: ${stored.getString("error")}" }
        check(stored.optString("status") == "running") { "after setProviderKey: $stored" }
        val out = call("turn", JSONObject().put("text", "hello"))
        check(out.getString("outcome") == "answered") { "turn: $out" }
        val transcript = out.getJSONArray("transcript")
        val last = transcript.getJSONArray(transcript.length() - 1)
        check(last.getString(0) == "assistant" && last.getString(1) == "Hello there.") {
            "last transcript entry: $last"
        }
    }

    private fun JSONArray.strings(): List<String> = (0 until length()).map { getString(it) }
}
