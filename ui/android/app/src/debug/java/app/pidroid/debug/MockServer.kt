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

        private fun events(sse: String): List<ByteArray> =
            sse.split("\n\n").filter { it.isNotBlank() }.map { "$it\n\n".toByteArray() }

        /** The content of the request's last message, as JSON text, when it is a user message. */
        private fun lastUserContent(body: String): String? = try {
            val messages = JSONObject(body).optJSONArray("messages")
            val last = messages?.optJSONObject(messages.length() - 1)
            if (last?.optString("role") == "user") last.opt("content")?.toString() else null
        } catch (e: JSONException) {
            null
        }
    }

    private val events: List<ByteArray> = events(sse)
    /** Numbers each scripted reply's tool call id (see [serve]). */
    private val calls = AtomicInteger()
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
                    if (path != "/v1/messages") {
                        log("mock: 404 for ${lines[0]}")
                        out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".toByteArray())
                        out.flush()
                        continue
                    }
                    val last = lastUserContent(body)?.takeUnless { it.contains("tool_result") }
                    // The fixtures all name their call `toolu_1`; a real call id is unique, and the feed
                    // keys tool rows by it, so each scripted reply gets its own.
                    val script = scripts.entries.firstOrNull { last?.contains(it.key) == true }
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
