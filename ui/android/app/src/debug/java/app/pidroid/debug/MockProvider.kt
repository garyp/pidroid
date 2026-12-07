package app.pidroid.debug

import java.io.IOException
import org.json.JSONObject

/**
 * Debug build only: the Kotlin handle of the in-app mock model server. The server is Rust
 * (`core/test-support/src/mock_provider.rs`, spec C25), shared with the Rust tests; it runs in
 * `libpidroid_core` on its own thread and tokio runtime, on 127.0.0.1:[PORT]. Its behavior (every
 * shipped provider API, the `(auth …)` suffix, the journey markers, `/v1/models`, `/page/…`,
 * `/mcp`) is documented there.
 */
class MockProvider private constructor(val origin: String) {
    /** Model requests the mock has served so far, of every API. */
    fun served(): Long = op("mockServed").getLong("served")

    /**
     * The next request whose text holds [STALL_MARKER] stalls [ms] (default [STALL_MS]) after its
     * first text delta.
     */
    fun armStall(ms: Long? = null) {
        op("mockArmStall", if (ms == null) JSONObject() else JSONObject().put("ms", ms))
    }

    /** Ends a stall in progress now; its reply then finishes as usual. */
    fun releaseStall() {
        op("mockReleaseStall")
    }

    private fun op(name: String, args: JSONObject = JSONObject()): JSONObject {
        val out = JSONObject(DebugNative.debugCall(name, args.toString()))
        check(!out.has("error")) { "$name: ${out.getString("error")}" }
        return out
    }

    companion object {
        /** `MOCK_PORT`: a fixed port, so the origin is the same in every process. */
        const val PORT = 18080
        /** `STALL_MARKER`: text a test sends to make its request stall (see [armStall]). */
        const val STALL_MARKER = "pidroid-stall-once"
        /** `STALL_MS`. */
        const val STALL_MS = 10_000L
        /** `TOOL_WRITE_MARKER`: the scripted tool write (the model asks to write `/files/notes.md`). */
        const val TOOL_WRITE_MARKER = "pidroid-tool-write"
        /**
         * The plain answer to a request whose own API's key header holds `test-key` (what every
         * self-test stores): the hello fixture's text and the mock's ` (auth ok)`.
         */
        const val KEYED_ANSWER = "Hello there. (auth ok)"
        /** `CALL_MARKER`: `pidroid-call:<tool> <json>`, the scripted call of any tool. */
        const val CALL_MARKER = "pidroid-call:"

        /**
         * The codemode kill journey's text (plan 2c Task 11, `codemode_kill_replay`): the model
         * calls `codemode` with Task 9's kill script, which counts once (`debug_count`), then
         * parks on the card of its `write` to `/files/r.md`.
         */
        val CODEMODE_KILL_MARKER: String = codemodeCall(
            "const n = await tools.debug_count({}); " +
                "await tools.write({path:\"/files/r.md\", content: String(n)}); " +
                "return [n, Math.random(), Date.now()]",
        )

        /**
         * The codemode spin's text (`codemode_spin_responsive`): a script whose loop body is
         * native work (`indexOf` over 4 MiB), which only the compute limit ends.
         */
        val CODEMODE_SPIN_MARKER: String =
            codemodeCall("const s = \"a\".repeat(4 << 20); for (;;) s.indexOf(\"x\");")

        /** `pidroid-call:codemode` with [code] as the script ([CALL_MARKER]). */
        fun codemodeCall(code: String): String = "${CALL_MARKER}codemode ${JSONObject().put("code", code)}"

        /**
         * Starts the mock through the debug JNI, or finds it running (idempotent). Throws
         * [IOException] with the core's reason when it cannot start (its port is taken).
         */
        fun start(): MockProvider {
            val out = JSONObject(DebugNative.startMockProvider())
            if (out.has("error")) throw IOException(out.getString("error"))
            return MockProvider(out.getString("origin"))
        }
    }
}
