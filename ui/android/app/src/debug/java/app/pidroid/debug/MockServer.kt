package app.pidroid.debug

import android.util.Log
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.Collections
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/**
 * Debug build only. Minimal HTTP/1.1 server on 127.0.0.1:[PORT] standing in for the Anthropic
 * API: every request gets [sse] as a chunked `text/event-stream`, one SSE event per chunk,
 * flushed per event, with no sleeps. Connections are kept alive (the Rust client pools them).
 *
 * Scripted turns ([scripts], marker to SSE): a request whose last message is a user message
 * containing a marker, with no `tool_result`, gets that marker's script instead: the tool write
 * ([TOOL_WRITE_MARKER], `anthropic_tool_write.sse`: the model asks to write `/files/notes.md`),
 * `render_ui` ([RENDER_UI_MARKER], `anthropic_render_ui.sse`) or `grep` ([GREP_MARKER],
 * `anthropic_tool_grep.sse`). The request after the tool ran ends with its `tool_result` and
 * gets [sse] again. Only the last message counts, so a later turn of a conversation whose
 * history holds an earlier marker and `tool_result` can be scripted too. Each scripted reply
 * gets its own call id (`toolu_s<n>`).
 *
 * Stall mode ([stallArmed]): the first request whose body contains [STALL_MARKER] stops for
 * [STALL_MS] after its first text delta, so the runtime can be poisoned mid-stream.
 *
 * Journey markers (the user journeys, `docs/testing/user-journeys.md`), read from the text of the
 * request's last message (before any effort markers, [lastIndex]) when it is a user message:
 * - `pidroid-call:<tool> <json>` ([CALL_MARKER]): the model calls `<tool>` with the JSON object
 *   that ends the line. The request after it ran ends with that call's `tool_result`, and the
 *   model answers `Tool result: <its text>` (`Tool error: ...` for an error result), so a test
 *   sees what the tool returned, whitespace folded and Markdown marks dropped ([echo]).
 *   [CODEMODE_KILL_MARKER] and [CODEMODE_SPIN_MARKER] are such calls of `codemode`.
 * - `pidroid-probe:<needle>` ([PROBE_MARKER]): the answer is `Probe found` when the request
 *   holds `<needle>` (the rest of the line) outside its last message (in the system prompt, or
 *   an earlier message), else `Probe missing`. The request is searched as Android's org.json
 *   writes it, with each `\/` read back as `/`, so a needle may hold a path (journey J31).
 * - `pidroid-probe-user:<needle>` ([PROBE_USER_MARKER]; the needle ends at the first whitespace):
 *   the same answer when the last message holds `<needle>` outside the marker and its needle
 *   (everything the turn added to what the user typed, such as an invoked skill's block, journey
 *   J28, or a prompt template's text, J34).
 * - `pidroid-attach-echo` ([ATTACH_ECHO_MARKER]): the answer lists the message's images (type and
 *   size from their bytes) and the `/inbox/attachments/` paths its text names.
 * - `pidroid-fail-runs:<token>` ([FAIL_MARKER]): the first [FAIL_ATTEMPTS] requests with that
 *   token are answered 500 (one run's first attempt and Durable's 3 retries), later ones normally.
 * - `pidroid-mcp-count` ([MCP_COUNT_MARKER]): the answer is `MCP calls: <n>`, the `tools/call`
 *   requests `/mcp` has answered so far.
 *
 * A surface's action turn is `<ui_action>{json}</ui_action>`: the A2UI action message as JSON, its
 * `<` escaped and the quotes of its strings escaped too, so a marker inside it would not read as
 * one. For such a turn the journey markers are read from the frame's `action.userMessage`
 * instead ([markerText]): a surface's button whose event carries
 * `userMessage = "pidroid-call:<tool> <json>"` makes the mock call `<tool>` when tapped.
 *
 * Paths under `/page/` serve the test web pages ([PAGES]) and redirects ([REDIRECTS]); the debug core rewrites the origins
 * `http://page.test`, `http://example.com` and `http://www.example.com` to this server, so `web_fetch` reaches them
 * through Rust's egress.
 *
 * `/mcp` is an MCP server over Streamable HTTP for the MCP journeys (J32–J33), as the Rust
 * `McpTestServer` (`core/test-support/src/mcp.rs`) answers ([serveMcp]); `/mcp-down` answers 503
 * to everything. The debug core rewrites `http://mcp.test` to this server.
 */
class MockServer(sse: String, private val scripts: Map<String, String>) : AutoCloseable {
    companion object {
        /** A fixed port, so the origin is the same in every process. */
        const val PORT = 18080
        /** Text a test sends to make its request stall (see [stallArmed]). */
        const val STALL_MARKER = "pidroid-stall-once"
        const val STALL_MS = 10_000L
        /** Text a test sends to get the scripted tool write (see the class doc). */
        const val TOOL_WRITE_MARKER = "pidroid-tool-write"
        /** Text a test sends to get the scripted `render_ui` call. */
        const val RENDER_UI_MARKER = "pidroid-render-ui"
        /** Text a test sends to get the scripted `grep` call. */
        const val GREP_MARKER = "pidroid-grep"
        /** `pidroid-call:<tool> <json>`: the scripted call of any tool (see the class doc). */
        const val CALL_MARKER = "pidroid-call:"
        /** `pidroid-probe:<needle>`: whether the request holds `<needle>` before its last message. */
        const val PROBE_MARKER = "pidroid-probe:"
        /** `pidroid-probe-user:<needle>`: whether the last message holds `<needle>` outside the marker. */
        const val PROBE_USER_MARKER = "pidroid-probe-user:"
        /** The answer describes the message's attachments. */
        const val ATTACH_ECHO_MARKER = "pidroid-attach-echo"
        /** `pidroid-fail-runs:<token>`: one failing run (see the class doc). */
        const val FAIL_MARKER = "pidroid-fail-runs:"
        /** Requests a failing run makes: the first attempt and Durable's 3 retries. */
        const val FAIL_ATTEMPTS = 4
        /** The answer counts the MCP tool calls (see the class doc). */
        const val MCP_COUNT_MARKER = "pidroid-mcp-count"
        /** The bearer token `/mcp` requires (journey J32). */
        const val MCP_TOKEN = "j32-token"
        /** The `tools` of `/mcp`'s `tools/list`: `echo` (read-only) and `add_note` (no hints). */
        val MCP_TOOLS: JSONArray = JSONArray()
            .put(
                JSONObject()
                    .put("name", "echo")
                    .put("description", "Returns its text unchanged.")
                    .put("inputSchema", textSchema())
                    .put("annotations", JSONObject().put("readOnlyHint", true)),
            )
            .put(
                JSONObject()
                    .put("name", "add_note")
                    .put("description", "Adds a note to the notebook.")
                    .put("inputSchema", textSchema()),
            )

        private fun textSchema() = JSONObject()
            .put("type", "object")
            .put("properties", JSONObject().put("text", JSONObject().put("type", "string")))
            .put("required", JSONArray().put("text"))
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

        /** Call ids of [CALL_MARKER] replies start with this. */
        private const val CALL_ID = "toolu_c"

        /** The web pages under `/page/` (served as `text/html`). */
        val PAGES = mapOf(
            "article.html" to """<!doctype html>
<html><head><title>Journey test page</title>
<script>var hidden = "script-text-must-not-show";</script>
<style>body { color: red }</style></head>
<body><h1>Field notes</h1>
<p>The heron waits by the river at dawn.</p>
<ul><li>first item</li><li>second item</li></ul>
<p><a href="https://example.org/more">More notes</a></p>
</body></html>
""",
        )

        /**
         * Redirects under `/page/` (served as `302 Found` with that `Location`): `moved.html` within
         * the site, `lan.html` to this server by its loopback address (another origin than
         * `http://page.test`, on the local network: the in-chat local-network card), `sub.html`
         * (fetched as `http://example.com/page/sub.html`) to a subdomain of its site, which a
         * "site and subdomains" grant covers (`example.com` is in the Public Suffix List's reach;
         * `.test` is not).
         */
        val REDIRECTS = mapOf(
            "moved.html" to "/page/article.html",
            "lan.html" to "http://127.0.0.1:$PORT/page/article.html",
            "sub.html" to "http://www.example.com/page/article.html",
        )

        private fun sseEvent(type: String, data: JSONObject) = "event: $type\ndata: $data\n\n"

        private fun messageStart() = sseEvent(
            "message_start",
            JSONObject().put("type", "message_start").put(
                "message",
                JSONObject().put("id", "msg_j").put("type", "message").put("role", "assistant")
                    .put("model", "claude-haiku-5-5").put("content", JSONArray())
                    .put("stop_reason", JSONObject.NULL).put("stop_sequence", JSONObject.NULL)
                    .put("usage", JSONObject().put("input_tokens", 10).put("output_tokens", 0)),
            ),
        )

        private fun messageEnd(stop: String) = sseEvent(
            "message_delta",
            JSONObject().put("type", "message_delta")
                .put("delta", JSONObject().put("stop_reason", stop).put("stop_sequence", JSONObject.NULL))
                .put("usage", JSONObject().put("output_tokens", 12)),
        ) + sseEvent("message_stop", JSONObject().put("type", "message_stop"))

        /** One answer of [text]. */
        fun textSse(text: String): String = messageStart() +
            sseEvent(
                "content_block_start",
                JSONObject().put("type", "content_block_start").put("index", 0)
                    .put("content_block", JSONObject().put("type", "text").put("text", "")),
            ) +
            sseEvent(
                "content_block_delta",
                JSONObject().put("type", "content_block_delta").put("index", 0)
                    .put("delta", JSONObject().put("type", "text_delta").put("text", text)),
            ) +
            sseEvent("content_block_stop", JSONObject().put("type", "content_block_stop").put("index", 0)) +
            messageEnd("end_turn")

        /** One answer that calls [tool] with [input] as call [id]. */
        fun toolCallSse(id: String, tool: String, input: JSONObject): String = messageStart() +
            sseEvent(
                "content_block_start",
                JSONObject().put("type", "content_block_start").put("index", 0).put(
                    "content_block",
                    JSONObject().put("type", "tool_use").put("id", id).put("name", tool).put("input", JSONObject()),
                ),
            ) +
            sseEvent(
                "content_block_delta",
                JSONObject().put("type", "content_block_delta").put("index", 0).put(
                    "delta",
                    JSONObject().put("type", "input_json_delta").put("partial_json", input.toString()),
                ),
            ) +
            sseEvent("content_block_stop", JSONObject().put("type", "content_block_stop").put("index", 0)) +
            messageEnd("tool_use")

        /** The text of a message's content: a string, or its text blocks joined. */
        private fun textOf(content: Any?): String = when (content) {
            is String -> content
            is JSONArray -> (0 until content.length()).mapNotNull { content.optJSONObject(it) }
                .filter { it.optString("type") == "text" }
                .joinToString("\n") { it.optString("text") }
            else -> ""
        }

        /**
         * The index of [messages]' last message before any trailing `system` ones (pi-ai 1.8.0
         * ends a request to a mid-conversation-effort model, Claude Sonnet 5.5 at a thinking
         * level, with an effort marker `{"role":"system","content":[],"output_config":{...}}`:
         * `insertThinkingLevelMessages` in `dist/api/anthropic-messages.js`), or -1.
         */
        private fun lastIndex(messages: JSONArray): Int {
            var i = messages.length() - 1
            while (i >= 0 && messages.optJSONObject(i)?.optString("role") == "system") i--
            return i
        }

        /** The request's last message (before any effort markers), when it is a user message. */
        private fun lastUser(body: String): JSONObject? = try {
            val messages = JSONObject(body).optJSONArray("messages")
            messages?.optJSONObject(lastIndex(messages))?.takeIf { it.optString("role") == "user" }
        } catch (e: JSONException) {
            null
        }

        /** What a test may assert on: whitespace folded, Markdown marks dropped, at most 600 chars. */
        fun echo(text: String): String =
            text.replace(Regex("[`*_#\\[\\]<>|\\\\~]"), " ").replace(Regex("\\s+"), " ").trim().take(600)

        /** `WxH` of a JPEG (its first SOF marker) or a PNG (IHDR), else `?`. */
        fun imageSize(bytes: ByteArray): String {
            fun u16(i: Int) = ((bytes[i].toInt() and 0xff) shl 8) or (bytes[i + 1].toInt() and 0xff)
            fun u32(i: Int) = (u16(i) shl 16) or u16(i + 2)
            if (bytes.size > 24 && bytes[0] == 0x89.toByte() && bytes[1] == 'P'.code.toByte()) return "${u32(16)}x${u32(20)}"
            if (bytes.size < 4 || bytes[0] != 0xFF.toByte() || bytes[1] != 0xD8.toByte()) return "?"
            var i = 2
            while (i + 9 < bytes.size) {
                if (bytes[i] != 0xFF.toByte()) return "?"
                val marker = bytes[i + 1].toInt() and 0xff
                if (marker in 0xC0..0xCF && marker != 0xC4 && marker != 0xC8 && marker != 0xCC) {
                    return "${u16(i + 7)}x${u16(i + 5)}"
                }
                i += 2 + u16(i + 2)
            }
            return "?"
        }

        private fun events(sse: String): List<ByteArray> =
            sse.split("\n\n").filter { it.isNotBlank() }.map { "$it\n\n".toByteArray() }

        /**
         * The text journey markers are read from: [text], or for a surface's action turn
         * (`<ui_action>{json}</ui_action>`, see the class doc) the action's `userMessage` (empty when
         * it has none or the frame does not parse).
         */
        fun markerText(text: String): String {
            val framed = text.trim()
            val open = "<ui_action>"
            val close = "</ui_action>"
            if (!framed.startsWith(open) || !framed.endsWith(close)) return text
            return try {
                JSONObject(framed.substring(open.length, framed.length - close.length))
                    .optJSONObject("a2ui")?.optJSONArray("messages")?.optJSONObject(0)
                    ?.optJSONObject("action")?.optString("userMessage", "") ?: ""
            } catch (e: JSONException) {
                ""
            }
        }

        /** The content of the request's last message, as JSON text, when it is a user message. */
        private fun lastUserContent(body: String): String? = lastUser(body)?.opt("content")?.toString()
    }

    private val events: List<ByteArray> = events(sse)
    /** Numbers each scripted reply's tool call id (see [serve]). */
    private val calls = AtomicInteger()
    /** Failed requests so far per [FAIL_MARKER] token. */
    private val failures = java.util.concurrent.ConcurrentHashMap<String, Int>()
    /** `tools/call` requests `/mcp` has answered ([MCP_COUNT_MARKER]). */
    private val mcpCalls = AtomicInteger()
    /** `Mcp-Session-Id`s `/mcp` has issued (`j-<n>`), each live until a DELETE ends it. */
    private val mcpSessions: MutableSet<String> = Collections.synchronizedSet(mutableSetOf())
    private val mcpSessionsIssued = AtomicInteger()
    /** Model requests served so far (`/v1/messages`). */
    val requests = AtomicInteger()
    private val server = ServerSocket(PORT, 50, InetAddress.getByName("127.0.0.1"))

    val origin: String get() = "http://127.0.0.1:${server.localPort}"
    val stallArmed = AtomicBoolean(false)

    /** Serving time (request read to last byte flushed) of each non-stalled request, in order. */
    val serveMs: MutableList<Double> = Collections.synchronizedList(mutableListOf())

    fun start(): MockServer {
        thread(isDaemon = true, name = "mock-accept") {
            while (!server.isClosed) {
                val sock = try {
                    server.accept()
                } catch (e: IOException) {
                    break
                }
                thread(isDaemon = true, name = "mock-conn") { serve(sock) }
            }
        }
        return this
    }

    override fun close() = server.close()

    private fun log(msg: String) {
        Log.i("Pidroid", msg)
    }

    private fun serve(sock: Socket) {
        try {
            sock.use {
                sock.tcpNoDelay = true
                val input = BufferedInputStream(sock.getInputStream())
                val out = sock.getOutputStream()
                while (true) {
                    val head = readHead(input) ?: return
                    val t0 = System.nanoTime()
                    val lines = head.split("\r\n")
                    val path = (lines[0].split(" ").getOrNull(1) ?: "").substringBefore('?')
                    val headers = lines.drop(1).filter { it.contains(':') }.associate {
                        it.substringBefore(':').trim().lowercase() to it.substringAfter(':').trim()
                    }
                    val body = readBody(input, headers)
                    if (path.startsWith("/page/")) {
                        servePage(out, path.removePrefix("/page/"))
                        continue
                    }
                    if (path == "/mcp" || path == "/mcp-down") {
                        serveMcp(out, lines[0].substringBefore(' '), path, headers, body)
                        continue
                    }
                    if (path != "/v1/messages") {
                        log("mock: 404 for ${lines[0]}")
                        out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".toByteArray())
                        out.flush()
                        continue
                    }
                    requests.incrementAndGet()
                    if (failThis(body)) {
                        val err = """{"type":"error","error":{"type":"api_error","message":"mock failure"}}""".toByteArray()
                        out.write(
                            ("HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\n" +
                                "Content-Length: ${err.size}\r\n\r\n").toByteArray() + err,
                        )
                        out.flush()
                        continue
                    }
                    val last = lastUserContent(body)?.takeUnless { it.contains("tool_result") }
                    // The fixtures all name their call `toolu_1`; a real call id is unique, and the feed
                    // keys tool rows by it, so each scripted reply gets its own.
                    val script = journey(body)?.let { events(it) }
                        ?: scripts.entries.firstOrNull { last?.contains(it.key) == true }
                            ?.let { events(it.value.replace("\"toolu_1\"", "\"toolu_s${calls.incrementAndGet()}\"")) }
                        ?: events
                    val stall = body.contains(STALL_MARKER) && stallArmed.compareAndSet(true, false)
                    out.write(
                        ("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n" +
                            "Cache-Control: no-cache\r\nTransfer-Encoding: chunked\r\n\r\n").toByteArray()
                    )
                    out.flush()
                    var stalled = false
                    for (ev in script) {
                        writeChunk(out, ev)
                        if (stall && !stalled && String(ev).contains("text_delta")) {
                            stalled = true
                            log("mock: stalling ${STALL_MS} ms after the first text delta")
                            Thread.sleep(STALL_MS)
                        }
                    }
                    out.write("0\r\n\r\n".toByteArray())
                    out.flush()
                    if (!stall) serveMs.add((System.nanoTime() - t0) / 1e6)
                }
            }
        } catch (e: IOException) {
            // The client went away (e.g. the stalled request aborted by a runtime restart).
            log("mock: connection ended: $e")
        }
    }

    /** Whether [body] is one of the first [FAIL_ATTEMPTS] requests of its [FAIL_MARKER] token. */
    private fun failThis(body: String): Boolean {
        val text = lastUser(body)?.let { textOf(it.opt("content")) } ?: return false
        val token = Regex(Regex.escape(FAIL_MARKER) + "(\\S+)").find(text)?.groupValues?.get(1) ?: return false
        val n = failures.merge(token, 1, Int::plus)!!
        if (n > FAIL_ATTEMPTS) return false
        log("mock: failing request $n of $FAIL_ATTEMPTS for $token")
        return true
    }

    /** A journey marker's answer for [body] (see the class doc), or null. */
    private fun journey(body: String): String? {
        val last = lastUser(body) ?: return null
        val content = last.opt("content")
        // A tool result of a `pidroid-call:` call: echo it.
        if (content is JSONArray) {
            for (i in 0 until content.length()) {
                val block = content.optJSONObject(i) ?: continue
                if (block.optString("type") != "tool_result" || !block.optString("tool_use_id").startsWith(CALL_ID)) continue
                val result = textOf(block.opt("content"))
                val label = if (block.optBoolean("is_error")) "Tool error" else "Tool result"
                return textSse("$label: ${echo(result)}")
            }
            if ((0 until content.length()).any { content.optJSONObject(it)?.optString("type") == "tool_result" }) return null
        }
        val text = markerText(textOf(content))
        Regex(Regex.escape(CALL_MARKER) + "([a-z_]+) (\\{[^\\n]*\\})").find(text)?.let { m ->
            val input = try {
                JSONObject(m.groupValues[2])
            } catch (e: JSONException) {
                return textSse("Bad pidroid-call JSON: ${echo(e.message ?: "")}")
            }
            return toolCallSse("$CALL_ID${calls.incrementAndGet()}", m.groupValues[1], input)
        }
        Regex(Regex.escape(PROBE_MARKER) + "([^\\n]+)").find(text)?.let { m ->
            // The system prompt, the earlier messages (Durable may send a changed section as a
            // message) and any effort marker after it; not the probe's own message, which holds
            // the needle.
            val request = JSONObject(body)
            request.optJSONArray("messages")?.let { it.remove(lastIndex(it)) }
            // Android's org.json writes every `/` as `\/`.
            val written = request.toString().replace("\\/", "/")
            return textSse(if (written.contains(m.groupValues[1].trim())) "Probe found" else "Probe missing")
        }
        // The needle ends at the first whitespace, so text the turn added after it on the same
        // line (a prompt template's `$1 (MARKER)`, J34) stays outside it.
        Regex(Regex.escape(PROBE_USER_MARKER) + "(\\S+)").find(text)?.let { m ->
            // The user message without every occurrence of the marker and its needle (what the
            // user typed), so only what the turn added around it can hold the needle.
            val needle = m.groupValues[1].trim()
            val rest = text.replace(PROBE_USER_MARKER + m.groupValues[1], "")
            return textSse(if (rest.contains(needle)) "Probe found" else "Probe missing")
        }
        if (text.contains(MCP_COUNT_MARKER)) return textSse("MCP calls: ${mcpCalls.get()}")
        if (text.contains(ATTACH_ECHO_MARKER)) {
            val images = mutableListOf<String>()
            if (content is JSONArray) {
                for (i in 0 until content.length()) {
                    val block = content.optJSONObject(i) ?: continue
                    if (block.optString("type") != "image") continue
                    val source = block.optJSONObject("source")
                    val bytes = try {
                        android.util.Base64.decode(source?.optString("data") ?: "", android.util.Base64.DEFAULT)
                    } catch (e: IllegalArgumentException) {
                        ByteArray(0)
                    }
                    images.add("${source?.optString("media_type")} ${imageSize(bytes)}")
                }
            }
            val paths = Regex("/inbox/attachments/\\S+").findAll(text).map { it.value.trimEnd('.', ',', ')') }.toList()
            return textSse(
                "Images: ${images.size} (${images.joinToString()}). Paths: ${paths.joinToString { it.substringAfterLast('/') }}",
            )
        }
        return null
    }

    /**
     * One request to `/mcp` or `/mcp-down`, answered as the Rust `McpTestServer` answers it with
     * `require_bearer` ([MCP_TOKEN]), `session` and `list_as_sse`: 401 without the token; POST
     * `initialize` as JSON with a new `Mcp-Session-Id: j-<n>`; later requests need a live session
     * id (404 otherwise); a notification 202; `tools/list` as one SSE `message` event; `tools/call`
     * as JSON (`echo` returns its `text`, `add_note` `Noted: <text>`). GET is 405 (no
     * server-to-client stream), DELETE ends the session (200). `/mcp-down` is 503 always.
     */
    private fun serveMcp(out: OutputStream, method: String, path: String, headers: Map<String, String>, body: String) {
        fun reply(status: String, type: String? = null, text: String = "", extra: String = "") {
            val bytes = text.toByteArray()
            out.write(
                ("HTTP/1.1 $status\r\n" + (type?.let { "Content-Type: $it\r\n" } ?: "") + extra +
                    "Content-Length: ${bytes.size}\r\n\r\n").toByteArray() + bytes,
            )
            out.flush()
        }
        fun json(msg: JSONObject, extra: String = "") = reply("200 OK", "application/json", msg.toString(), extra)
        fun result(id: Any, result: JSONObject) = JSONObject().put("jsonrpc", "2.0").put("id", id).put("result", result)
        fun error(id: Any, code: Int, text: String) = JSONObject().put("jsonrpc", "2.0").put("id", id)
            .put("error", JSONObject().put("code", code).put("message", text))

        if (path == "/mcp-down") return reply("503 Service Unavailable")
        if (headers["authorization"] != "Bearer $MCP_TOKEN") return reply("401 Unauthorized")
        val sessionOk = headers["mcp-session-id"]?.let { it in mcpSessions } == true
        when (method) {
            "POST" -> {}
            "DELETE" -> {
                if (!sessionOk) return reply("404 Not Found")
                mcpSessions.remove(headers["mcp-session-id"])
                return reply("200 OK")
            }
            else -> return reply("405 Method Not Allowed")
        }
        if (headers["content-type"]?.startsWith("application/json") != true) {
            return reply("415 Unsupported Media Type")
        }
        val msg = try {
            JSONObject(body)
        } catch (e: JSONException) {
            return json(error(JSONObject.NULL, -32700, "parse error"))
        }
        val rpc = msg.optString("method")
        val id = msg.opt("id")
        if (id == null) {
            // A notification (or a response): accepted.
            if (!sessionOk && rpc != "notifications/initialized") return reply("404 Not Found")
            return reply("202 Accepted")
        }
        if (rpc == "initialize") {
            val sid = "j-${mcpSessionsIssued.incrementAndGet()}"
            mcpSessions.add(sid)
            log("mcp: initialize, session $sid")
            val init = JSONObject()
                .put("protocolVersion", "2025-11-25")
                .put("capabilities", JSONObject().put("tools", JSONObject().put("listChanged", false)))
                .put("serverInfo", JSONObject().put("name", "pidroid-mock-mcp").put("version", "1.0.0"))
            return json(result(id, init), "Mcp-Session-Id: $sid\r\n")
        }
        if (!sessionOk) return reply("404 Not Found")
        when (rpc) {
            "ping" -> json(result(id, JSONObject()))
            "tools/list" -> reply(
                "200 OK",
                "text/event-stream",
                "event: message\ndata: ${result(id, JSONObject().put("tools", MCP_TOOLS))}\n\n",
            )
            "tools/call" -> {
                val params = msg.optJSONObject("params")
                val name = params?.optString("name") ?: ""
                val text = params?.optJSONObject("arguments")?.optString("text") ?: ""
                mcpCalls.incrementAndGet()
                log("mcp: tools/call $name")
                fun content(t: String) = JSONObject()
                    .put("content", JSONArray().put(JSONObject().put("type", "text").put("text", t)))
                json(
                    when (name) {
                        "echo" -> result(id, content(text))
                        "add_note" -> result(id, content("Noted: $text"))
                        else -> error(id, -32602, "unknown tool: $name")
                    },
                )
            }
            else -> json(error(id, -32601, "method not found: $rpc"))
        }
    }

    /** A test web page ([PAGES]), a redirect ([REDIRECTS]), or 404. */
    private fun servePage(out: OutputStream, name: String) {
        val page = PAGES[name]
        val target = REDIRECTS[name]
        if (target != null) {
            out.write("HTTP/1.1 302 Found\r\nLocation: $target\r\nContent-Length: 0\r\n\r\n".toByteArray())
        } else if (page == null) {
            out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".toByteArray())
        } else {
            val bytes = page.toByteArray()
            out.write(
                ("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n" +
                    "Content-Length: ${bytes.size}\r\n\r\n").toByteArray() + bytes,
            )
        }
        out.flush()
    }

    private fun writeChunk(out: OutputStream, data: ByteArray) {
        out.write("${Integer.toHexString(data.size)}\r\n".toByteArray())
        out.write(data)
        out.write("\r\n".toByteArray())
        out.flush()
    }

    /** Reads up to the blank line ending the request head; `null` at end of stream. */
    private fun readHead(input: InputStream): String? {
        val buf = ByteArrayOutputStream()
        var matched = 0
        val end = byteArrayOf('\r'.code.toByte(), '\n'.code.toByte(), '\r'.code.toByte(), '\n'.code.toByte())
        while (matched < 4) {
            val b = input.read()
            if (b < 0) return null
            buf.write(b)
            matched = if (b.toByte() == end[matched]) matched + 1 else if (b == '\r'.code) 1 else 0
        }
        return buf.toString(Charsets.ISO_8859_1.name())
    }

    private fun readBody(input: InputStream, headers: Map<String, String>): String {
        headers["content-length"]?.toIntOrNull()?.let { return String(readExactly(input, it)) }
        if (headers["transfer-encoding"]?.contains("chunked", ignoreCase = true) == true) {
            val body = ByteArrayOutputStream()
            while (true) {
                val size = readLine(input).substringBefore(';').trim().toInt(16)
                if (size == 0) {
                    while (readLine(input).isNotEmpty()) { /* trailers */ }
                    break
                }
                body.write(readExactly(input, size))
                readLine(input)
            }
            return body.toString(Charsets.UTF_8.name())
        }
        return ""
    }

    private fun readExactly(input: InputStream, n: Int): ByteArray {
        val bytes = ByteArray(n)
        var off = 0
        while (off < n) {
            val r = input.read(bytes, off, n - off)
            if (r < 0) throw IOException("eof in body")
            off += r
        }
        return bytes
    }

    private fun readLine(input: InputStream): String {
        val sb = StringBuilder()
        while (true) {
            val b = input.read()
            if (b < 0) throw IOException("eof in chunked body")
            if (b == '\n'.code) return sb.toString().trimEnd('\r')
            sb.append(b.toChar())
        }
    }
}
