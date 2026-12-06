package app.pidroid.debug

import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/**
 * Debug build only. The model APIs the in-app mock ([MockServer]) answers, one per `apis` entry of
 * the shipped provider table: each API's request path, how its request body holds the
 * conversation, the SSE stream it answers with and the header that carries the key. The paths,
 * header slots and stream shapes are the Task 1 spike record
 * (`docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md`; the Rust fixtures
 * `core/pidroid-core/tests/fixtures/providers/<api>/{text,tool}.sse`).
 *
 * A row's base path varies (`/v1`, `/openai/v1`, `/api/coding/paas/v4`, none), so [of] routes by
 * the API's own path suffix. Mistral posts to `<base>/chat/completions` too, so [of] cannot tell
 * it from OpenAI completions; [MistralConversations] answers in the same shape and is kept for
 * completeness.
 */
enum class MockApi {
    AnthropicMessages,
    OpenAiCompletions,
    OpenAiResponses,
    GoogleGenerativeAi,
    MistralConversations;

    /** A tool's result in a request: the call it answers, its text, whether it is an error. */
    data class ToolResult(val callId: String, val text: String, val isError: Boolean)

    /** The key `auth` expects behind this API's header slot. */
    private fun slot(): Pair<String, String> = when (this) {
        AnthropicMessages -> "x-api-key" to ""
        GoogleGenerativeAi -> "x-goog-api-key" to ""
        else -> "authorization" to "Bearer "
    }

    /**
     * `ok` when this API's own header holds `test-key` (with its prefix), `none` when the request
     * carries no credential header at all, else `wrong`: a wrong key, a wrong prefix, or the key in
     * another API's header. [headers] has lowercase names.
     */
    fun auth(headers: Map<String, String>): String {
        val (name, prefix) = slot()
        val own = headers[name]
        if (own != null) return if (own == prefix + KEY) "ok" else "wrong"
        return if (SLOTS.any { headers.containsKey(it) }) "wrong" else "none"
    }

    private val key: String
        get() = when (this) {
            AnthropicMessages, OpenAiCompletions, MistralConversations -> "messages"
            OpenAiResponses -> "input"
            GoogleGenerativeAi -> "contents"
        }

    private fun messages(body: String): JSONArray? = try {
        JSONObject(body).optJSONArray(key)
    } catch (e: JSONException) {
        null
    }

    /**
     * The index of [a]'s last message before any trailing `system` ones (pi-ai 1.8.0 ends a
     * request to a mid-conversation-effort model with an effort marker
     * `{"role":"system","content":[],"output_config":{...}}`), or -1.
     */
    private fun lastIndex(a: JSONArray): Int {
        var i = a.length() - 1
        while (i >= 0 && a.optJSONObject(i)?.optString("role") == "system") i--
        return i
    }

    private fun lastMessage(body: String): JSONObject? = messages(body)?.let { it.optJSONObject(lastIndex(it)) }

    /** The text of a message's [content]: a string, or its text blocks joined with newlines. */
    private fun textOf(content: Any?): String = when (content) {
        is String -> content
        is JSONArray -> (0 until content.length()).mapNotNull { content.optJSONObject(it) }
            .filter { it.optString("type") in TEXT_TYPES }
            .joinToString("\n") { it.optString("text") }
        else -> ""
    }

    private fun googleText(m: JSONObject): String = m.optJSONArray("parts")?.let { p ->
        (0 until p.length()).mapNotNull { p.optJSONObject(it) }.filter { it.has("text") }
            .joinToString("\n") { it.optString("text") }
    } ?: ""

    /**
     * The text of the request's last message, when it is a user message and not a tool result,
     * else null (also for a body that is not JSON). `system` messages after it (effort markers)
     * are skipped.
     */
    fun lastUserText(body: String): String? {
        val m = lastMessage(body) ?: return null
        if (m.optString("role") != "user") return null
        return when (this) {
            GoogleGenerativeAi -> if (hasPart(m, "functionResponse")) null else googleText(m)
            AnthropicMessages -> {
                val c = m.opt("content")
                if (c is JSONArray && (0 until c.length()).any { c.optJSONObject(it)?.optString("type") == "tool_result" }) {
                    null
                } else {
                    textOf(c)
                }
            }
            else -> textOf(m.opt("content"))
        }
    }

    private fun hasPart(m: JSONObject, name: String): Boolean = m.optJSONArray("parts")?.let { p ->
        (0 until p.length()).any { p.optJSONObject(it)?.has(name) == true }
    } == true

    /** The tool result the request's last message carries, or null. */
    fun lastToolResult(body: String): ToolResult? {
        val a = messages(body) ?: return null
        val i = lastIndex(a)
        val m = a.optJSONObject(i) ?: return null
        return when (this) {
            AnthropicMessages -> {
                val c = m.optJSONArray("content") ?: return null
                (0 until c.length()).mapNotNull { c.optJSONObject(it) }
                    .firstOrNull { it.optString("type") == "tool_result" }
                    ?.let { ToolResult(it.optString("tool_use_id"), textOf(it.opt("content")), it.optBoolean("is_error")) }
            }
            OpenAiCompletions, MistralConversations ->
                if (m.optString("role") != "tool") null
                else ToolResult(m.optString("tool_call_id"), textOf(m.opt("content")), false)
            OpenAiResponses ->
                if (m.optString("type") != "function_call_output") null
                else ToolResult(m.optString("call_id"), m.optString("output"), false)
            GoogleGenerativeAi -> {
                val parts = m.optJSONArray("parts") ?: return null
                val r = (0 until parts.length()).mapNotNull { parts.optJSONObject(it)?.optJSONObject("functionResponse") }
                    .firstOrNull() ?: return null
                val response = r.optJSONObject("response")
                val failed = response?.has("error") == true
                // A functionResponse may carry no id: then the call is the previous turn's.
                val id = r.optString("id").ifEmpty {
                    a.optJSONObject(i - 1)?.optJSONArray("parts")?.let { p ->
                        (0 until p.length()).mapNotNull { p.optJSONObject(it)?.optJSONObject("functionCall") }
                            .firstOrNull()?.optString("id")
                    } ?: ""
                }
                ToolResult(id, response?.optString(if (failed) "error" else "output") ?: "", failed)
            }
        }
    }

    /** The images of the request's last message as (media type, base64). */
    fun images(body: String): List<Pair<String, String>> {
        val m = lastMessage(body) ?: return emptyList()
        val out = mutableListOf<Pair<String, String>>()
        fun dataUrl(url: String) {
            val head = url.substringBefore(";base64,", "")
            if (head.startsWith("data:")) out.add(head.removePrefix("data:") to url.substringAfter(";base64,"))
        }
        val c = if (this == GoogleGenerativeAi) m.optJSONArray("parts") else m.optJSONArray("content")
        for (j in 0 until (c?.length() ?: 0)) {
            val b = c!!.optJSONObject(j) ?: continue
            when (b.optString("type")) {
                "image" -> b.optJSONObject("source")?.let { out.add(it.optString("media_type") to it.optString("data")) }
                "image_url" -> b.opt("image_url").let { u ->
                    dataUrl(if (u is JSONObject) u.optString("url") else u?.toString() ?: "")
                }
                "input_image" -> dataUrl(b.optString("image_url"))
            }
            b.optJSONObject("inlineData")?.let { out.add(it.optString("mimeType") to it.optString("data")) }
        }
        return out
    }

    /**
     * The request without its last message (and the effort markers after it): the system prompt
     * and the earlier messages, as text with each `\/` read back as `/` (Android's org.json
     * writes every `/` escaped), for the probe journey.
     */
    fun beforeLast(body: String): String {
        val request = JSONObject(body)
        request.optJSONArray(key)?.let { a ->
            val i = lastIndex(a)
            if (i >= 0) a.remove(i)
        }
        return request.toString().replace("\\/", "/")
    }

    /** Whether the SSE [event] (one `\n\n`-ended block of [text]) carries answer text. */
    fun hasTextDelta(event: String): Boolean = when (this) {
        AnthropicMessages -> event.contains("\"text_delta\"")
        OpenAiCompletions, MistralConversations -> NONEMPTY_CONTENT.containsMatchIn(event)
        OpenAiResponses -> event.contains("event: response.output_text.delta")
        GoogleGenerativeAi -> NONEMPTY_TEXT.containsMatchIn(event)
    }

    /** One answer of [text], as this API's SSE stream. */
    fun text(text: String, model: String): String = when (this) {
        AnthropicMessages -> anthropicStart(model) +
            sse("content_block_start", obj("type" to "content_block_start", "index" to 0,
                "content_block" to obj("type" to "text", "text" to ""))) +
            sse("content_block_delta", obj("type" to "content_block_delta", "index" to 0,
                "delta" to obj("type" to "text_delta", "text" to text))) +
            sse("content_block_stop", obj("type" to "content_block_stop", "index" to 0)) +
            anthropicEnd("end_turn")
        OpenAiCompletions, MistralConversations ->
            chunk(model, obj("role" to "assistant", "content" to ""), null) +
                chunk(model, obj("content" to text), null) +
                chunk(model, obj(), "stop", usage = true) + DONE
        OpenAiResponses -> {
            val msg = { status: String, content: JSONArray ->
                obj("type" to "message", "id" to "msg_mock", "status" to status, "role" to "assistant", "content" to content)
            }
            val part = obj("type" to "output_text", "text" to text, "annotations" to JSONArray())
            responsesEvent("response.created", obj("response" to responseObj(model, "in_progress", JSONArray()))) +
                responsesEvent("response.output_item.added", obj("output_index" to 0, "item" to msg("in_progress", JSONArray()))) +
                responsesEvent("response.content_part.added", obj("item_id" to "msg_mock", "output_index" to 0,
                    "content_index" to 0, "part" to obj("type" to "output_text", "text" to "", "annotations" to JSONArray()))) +
                responsesEvent("response.output_text.delta", obj("item_id" to "msg_mock", "output_index" to 0,
                    "content_index" to 0, "delta" to text)) +
                responsesEvent("response.output_text.done", obj("item_id" to "msg_mock", "output_index" to 0,
                    "content_index" to 0, "text" to text)) +
                responsesEvent("response.output_item.done", obj("output_index" to 0,
                    "item" to msg("completed", JSONArray().put(part)))) +
                responsesEvent("response.completed", obj("response" to responseObj(model, "completed",
                    JSONArray().put(msg("completed", JSONArray().put(part))), usage = true)))
        }
        GoogleGenerativeAi -> data(googleChunk(model, JSONObject().put("text", text), "STOP"))
    }

    /** One answer that calls [tool] with [input] as call [id], as this API's SSE stream. */
    fun toolCall(id: String, tool: String, input: JSONObject, model: String): String = when (this) {
        AnthropicMessages -> anthropicStart(model) +
            sse("content_block_start", obj("type" to "content_block_start", "index" to 0,
                "content_block" to obj("type" to "tool_use", "id" to id, "name" to tool, "input" to JSONObject()))) +
            sse("content_block_delta", obj("type" to "content_block_delta", "index" to 0,
                "delta" to obj("type" to "input_json_delta", "partial_json" to input.toString()))) +
            sse("content_block_stop", obj("type" to "content_block_stop", "index" to 0)) +
            anthropicEnd("tool_use")
        OpenAiCompletions, MistralConversations ->
            chunk(model, obj("role" to "assistant", "content" to JSONObject.NULL, "tool_calls" to JSONArray().put(
                obj("index" to 0, "id" to id, "type" to "function",
                    "function" to obj("name" to tool, "arguments" to "")))), null) +
                chunk(model, obj("tool_calls" to JSONArray().put(
                    obj("index" to 0, "function" to obj("arguments" to input.toString())))), null) +
                chunk(model, obj(), "tool_calls", usage = true) + DONE
        OpenAiResponses -> {
            val args = input.toString()
            val item = { status: String, arguments: String ->
                obj("type" to "function_call", "id" to "fc_mock", "call_id" to id, "name" to tool,
                    "arguments" to arguments, "status" to status)
            }
            responsesEvent("response.created", obj("response" to responseObj(model, "in_progress", JSONArray()))) +
                responsesEvent("response.output_item.added", obj("output_index" to 0, "item" to item("in_progress", ""))) +
                responsesEvent("response.function_call_arguments.delta", obj("item_id" to "fc_mock",
                    "output_index" to 0, "delta" to args)) +
                responsesEvent("response.function_call_arguments.done", obj("item_id" to "fc_mock",
                    "output_index" to 0, "arguments" to args)) +
                responsesEvent("response.output_item.done", obj("output_index" to 0, "item" to item("completed", args))) +
                responsesEvent("response.completed", obj("response" to responseObj(model, "completed",
                    JSONArray().put(item("completed", args)), usage = true)))
        }
        GoogleGenerativeAi -> data(googleChunk(model,
            JSONObject().put("functionCall", obj("id" to id, "name" to tool, "args" to input)), "STOP"))
    }

    companion object {
        /** The only key the mock accepts. */
        const val KEY = "test-key"

        private val SLOTS = listOf("x-api-key", "authorization", "x-goog-api-key")
        private val TEXT_TYPES = setOf("text", "input_text")
        private val NONEMPTY_CONTENT = Regex("\"content\":\"[^\"]")
        private val NONEMPTY_TEXT = Regex("\"text\":\"[^\"]")
        private const val DONE = "data: [DONE]\n\n"

        /**
         * The API a request to [path] (no query) speaks, by the API's own path suffix (a row's base
         * path comes before it), or null: only POST is a model call.
         */
        fun of(method: String, path: String): MockApi? {
            if (method != "POST") return null
            return when {
                path.endsWith("/messages") -> AnthropicMessages
                path.endsWith("/chat/completions") -> OpenAiCompletions
                path.endsWith("/responses") -> OpenAiResponses
                path.endsWith(":streamGenerateContent") -> GoogleGenerativeAi
                else -> null
            }
        }

        private fun obj(vararg p: Pair<String, Any>): JSONObject = JSONObject().also { o -> p.forEach { o.put(it.first, it.second) } }

        private fun data(o: JSONObject) = "data: $o\n\n"

        private fun sse(type: String, o: JSONObject) = "event: $type\ndata: $o\n\n"

        private fun responsesEvent(type: String, o: JSONObject) = sse(type, o.put("type", type))

        private fun anthropicStart(model: String) = sse(
            "message_start",
            obj("type" to "message_start", "message" to obj(
                "id" to "msg_j", "type" to "message", "role" to "assistant", "model" to model,
                "content" to JSONArray(), "stop_reason" to JSONObject.NULL, "stop_sequence" to JSONObject.NULL,
                "usage" to obj("input_tokens" to 10, "output_tokens" to 0))),
        )

        private fun anthropicEnd(stop: String) = sse(
            "message_delta",
            obj("type" to "message_delta", "delta" to obj("stop_reason" to stop, "stop_sequence" to JSONObject.NULL),
                "usage" to obj("output_tokens" to 12)),
        ) + sse("message_stop", obj("type" to "message_stop"))

        /** A chat completion chunk (OpenAI completions, Mistral). */
        private fun chunk(model: String, delta: JSONObject, finish: String?, usage: Boolean = false): String {
            val o = obj("id" to "chatcmpl-mock", "object" to "chat.completion.chunk", "created" to 1795608000,
                "model" to model, "choices" to JSONArray().put(
                    obj("index" to 0, "delta" to delta, "finish_reason" to (finish ?: JSONObject.NULL))))
            if (usage) o.put("usage", obj("prompt_tokens" to 10, "completion_tokens" to 12, "total_tokens" to 22))
            return data(o)
        }

        private fun responseObj(model: String, status: String, output: JSONArray, usage: Boolean = false): JSONObject {
            val o = obj("id" to "resp_mock", "object" to "response", "created_at" to 1795608000,
                "status" to status, "model" to model, "output" to output)
            if (usage) {
                o.put("usage", obj("input_tokens" to 10, "output_tokens" to 12, "total_tokens" to 22,
                    "input_tokens_details" to obj("cached_tokens" to 0),
                    "output_tokens_details" to obj("reasoning_tokens" to 0)))
            }
            return o
        }

        private fun googleChunk(model: String, part: JSONObject, finish: String) = obj(
            "candidates" to JSONArray().put(obj(
                "content" to obj("parts" to JSONArray().put(part), "role" to "model"),
                "finishReason" to finish, "index" to 0)),
            "usageMetadata" to obj("promptTokenCount" to 10, "candidatesTokenCount" to 12, "totalTokenCount" to 22),
            "modelVersion" to model, "responseId" to "resp_mock",
        )
    }
}
