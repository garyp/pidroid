package app.pidroid.debug

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The debug mock model's per-API pieces (`MockApi`): routes, request parsing, SSE, auth. */
class MockApiTest {
    /** Each shipped base path (builtin-models.json) with the API's own suffix. */
    @Test
    fun routes_each_api() {
        val bases = listOf("", "/v1", "/anthropic", "/api", "/inference", "/openai/v1", "/api/v1", "/coding/v1")
        for (base in bases) {
            assertEquals(MockApi.AnthropicMessages, MockApi.of("POST", "$base/v1/messages"))
            assertEquals(MockApi.OpenAiCompletions, MockApi.of("POST", "$base/chat/completions"))
            assertEquals(MockApi.OpenAiResponses, MockApi.of("POST", "$base/responses"))
        }
        assertEquals(MockApi.OpenAiCompletions, MockApi.of("POST", "/api/coding/paas/v4/chat/completions"))
        assertEquals(MockApi.OpenAiCompletions, MockApi.of("POST", "/compatible-mode/v1/chat/completions"))
        assertEquals(
            MockApi.GoogleGenerativeAi,
            MockApi.of("POST", "/v1beta/models/gemini-x:streamGenerateContent"),
        )
        // Mistral's path is OpenAI completions' (`/v1/chat/completions`): the two answer alike.
        assertEquals(MockApi.OpenAiCompletions, MockApi.of("POST", "/v1/chat/completions"))
        assertNull(MockApi.of("GET", "/v1/messages"))
        assertNull(MockApi.of("POST", "/v1/models"))
        assertNull(MockApi.of("POST", "/mcp"))
        assertNull(MockApi.of("POST", "/page/article.html"))
    }

    private val anthropicBody = """{"model":"m","system":"s","messages":[
        {"role":"user","content":"first"},{"role":"assistant","content":[{"type":"text","text":"a"}]},
        {"role":"user","content":[{"type":"text","text":"line one"},{"type":"text","text":"line two"}]},
        {"role":"system","content":[],"output_config":{"effort":"low"}}]}"""
    private val completionsBody = """{"model":"m","messages":[{"role":"system","content":"s"},
        {"role":"user","content":"old"},{"role":"assistant","content":"a"},
        {"role":"user","content":[{"type":"text","text":"hello there"}]}]}"""
    private val mistralBody = """{"model":"m","messages":[{"role":"system","content":"s"},
        {"role":"user","content":"mistral text"}]}"""
    private val responsesBody = """{"model":"m","instructions":"s","input":[
        {"role":"user","content":[{"type":"input_text","text":"old"}]},
        {"type":"message","role":"assistant","content":[{"type":"output_text","text":"a"}]},
        {"role":"user","content":[{"type":"input_text","text":"responses text"}]}]}"""
    private val googleBody = """{"systemInstruction":{"parts":[{"text":"s"}]},"contents":[
        {"role":"user","parts":[{"text":"old"}]},{"role":"model","parts":[{"text":"a"}]},
        {"role":"user","parts":[{"text":"google text"}]}]}"""

    @Test
    fun parses_each_request_format() {
        assertEquals("line one\nline two", MockApi.AnthropicMessages.lastUserText(anthropicBody))
        assertEquals("hello there", MockApi.OpenAiCompletions.lastUserText(completionsBody))
        assertEquals("mistral text", MockApi.MistralConversations.lastUserText(mistralBody))
        assertEquals("responses text", MockApi.OpenAiResponses.lastUserText(responsesBody))
        assertEquals("google text", MockApi.GoogleGenerativeAi.lastUserText(googleBody))
        assertNull(MockApi.AnthropicMessages.lastUserText("not json"))
        // A request that ends with a tool result has no user text.
        assertNull(
            MockApi.AnthropicMessages.lastUserText(
                """{"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"x"}]}]}""",
            ),
        )
        assertNull(
            MockApi.OpenAiCompletions.lastUserText("""{"messages":[{"role":"tool","tool_call_id":"c","content":"x"}]}"""),
        )
        assertNull(
            MockApi.OpenAiResponses.lastUserText(
                """{"input":[{"type":"function_call_output","call_id":"c","output":"x"}]}""",
            ),
        )
        assertNull(
            MockApi.GoogleGenerativeAi.lastUserText(
                """{"contents":[{"role":"user","parts":[{"functionResponse":{"name":"n","response":{"output":"x"}}}]}]}""",
            ),
        )
    }

    @Test
    fun parses_each_tool_result() {
        assertEquals(
            MockApi.ToolResult("toolu_c1", "out", false),
            MockApi.AnthropicMessages.lastToolResult(
                """{"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_c1","content":[{"type":"text","text":"out"}]}]}]}""",
            ),
        )
        assertEquals(
            MockApi.ToolResult("toolu_c1", "bad", true),
            MockApi.AnthropicMessages.lastToolResult(
                """{"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_c1","is_error":true,"content":"bad"}]}]}""",
            ),
        )
        assertEquals(
            MockApi.ToolResult("toolu_c2", "out", false),
            MockApi.OpenAiCompletions.lastToolResult(
                """{"messages":[{"role":"tool","tool_call_id":"toolu_c2","content":"out"}]}""",
            ),
        )
        assertEquals(
            MockApi.ToolResult("toolu_c3|fc_1", "out", false),
            MockApi.OpenAiResponses.lastToolResult(
                """{"input":[{"type":"function_call_output","call_id":"toolu_c3|fc_1","output":"out"}]}""",
            ),
        )
        assertEquals(
            MockApi.ToolResult("toolu_c4", "boom", true),
            MockApi.GoogleGenerativeAi.lastToolResult(
                """{"contents":[{"role":"model","parts":[{"functionCall":{"id":"toolu_c4","name":"n","args":{}}}]},
                {"role":"user","parts":[{"functionResponse":{"name":"n","response":{"error":"boom"}}}]}]}""",
            ),
        )
        assertNull(MockApi.AnthropicMessages.lastToolResult(anthropicBody))
    }

    @Test
    fun parses_images_and_the_request_before_its_last_message() {
        val img = """{"messages":[{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"QUJD"}}]}]}"""
        assertEquals(listOf("image/png" to "QUJD"), MockApi.AnthropicMessages.images(img))
        val url = """{"messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/jpeg;base64,QUJD"}}]}]}"""
        assertEquals(listOf("image/jpeg" to "QUJD"), MockApi.OpenAiCompletions.images(url))
        val resp = """{"input":[{"role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,QUJD"}]}]}"""
        assertEquals(listOf("image/png" to "QUJD"), MockApi.OpenAiResponses.images(resp))
        val goog = """{"contents":[{"role":"user","parts":[{"inlineData":{"mimeType":"image/png","data":"QUJD"}}]}]}"""
        assertEquals(listOf("image/png" to "QUJD"), MockApi.GoogleGenerativeAi.images(goog))
        val before = MockApi.OpenAiCompletions.beforeLast(completionsBody)
        assertTrue(before.contains("old") && before.contains("\"s\""))
        assertTrue(!before.contains("hello there"))
        assertTrue(!MockApi.AnthropicMessages.beforeLast(anthropicBody).contains("line one"))
        assertTrue(MockApi.AnthropicMessages.beforeLast(anthropicBody).contains("first"))
        assertTrue(!MockApi.GoogleGenerativeAi.beforeLast(googleBody).contains("google text"))
        assertTrue(!MockApi.OpenAiResponses.beforeLast(responsesBody).contains("responses text"))
    }

    /** The events of an SSE stream: (`event:` name or null, parsed `data:` JSON or the raw text). */
    private fun events(sse: String): List<Pair<String?, Any>> =
        sse.split("\n\n").filter { it.isNotBlank() }.map { block ->
            val lines = block.lines()
            val name = lines.firstOrNull { it.startsWith("event: ") }?.removePrefix("event: ")
            val data = lines.first { it.startsWith("data: ") }.removePrefix("data: ")
            name to (if (data == "[DONE]") data else JSONObject(data))
        }

    private fun objs(sse: String) = events(sse).map { it.second }.filterIsInstance<JSONObject>()

    /** The text an API's stream carries, by that API's own delta shape. */
    private fun textOf(api: MockApi, sse: String): String = when (api) {
        MockApi.AnthropicMessages -> objs(sse).filter { it.optString("type") == "content_block_delta" }
            .joinToString("") { it.getJSONObject("delta").optString("text") }
        MockApi.OpenAiCompletions, MockApi.MistralConversations -> objs(sse).joinToString("") {
            it.getJSONArray("choices").getJSONObject(0).getJSONObject("delta").optString("content", "")
        }
        MockApi.OpenAiResponses -> objs(sse).filter { it.optString("type") == "response.output_text.delta" }
            .joinToString("") { it.getString("delta") }
        MockApi.GoogleGenerativeAi -> objs(sse).joinToString("") { c ->
            val parts = c.getJSONArray("candidates").getJSONObject(0).getJSONObject("content").getJSONArray("parts")
            (0 until parts.length()).joinToString("") { parts.getJSONObject(it).optString("text") }
        }
    }

    /** The one tool call an API's stream carries: (id, name, input), by that API's own shape. */
    private fun callOf(api: MockApi, sse: String): Triple<String, String, JSONObject> {
        val o = objs(sse)
        return when (api) {
            MockApi.AnthropicMessages -> {
                val b = o.first { it.optString("type") == "content_block_start" }.getJSONObject("content_block")
                val json = o.filter { it.optString("type") == "content_block_delta" }
                    .joinToString("") { it.getJSONObject("delta").getString("partial_json") }
                assertEquals("tool_use", b.getString("type"))
                val stop = o.first { it.optString("type") == "message_delta" }.getJSONObject("delta")
                assertEquals("tool_use", stop.getString("stop_reason"))
                Triple(b.getString("id"), b.getString("name"), JSONObject(json))
            }
            MockApi.OpenAiCompletions, MockApi.MistralConversations -> {
                val calls = o.flatMap { c ->
                    val d = c.getJSONArray("choices").getJSONObject(0).getJSONObject("delta")
                    d.optJSONArray("tool_calls")?.let { a -> (0 until a.length()).map { a.getJSONObject(it) } }
                        ?: emptyList()
                }
                val args = calls.joinToString("") { it.getJSONObject("function").optString("arguments") }
                val finish = o.last().getJSONArray("choices").getJSONObject(0).getString("finish_reason")
                assertEquals("tool_calls", finish)
                val first = calls.first()
                Triple(first.getString("id"), first.getJSONObject("function").getString("name"), JSONObject(args))
            }
            MockApi.OpenAiResponses -> {
                val item = o.first { it.optString("type") == "response.output_item.added" }.getJSONObject("item")
                val args = o.first { it.optString("type") == "response.function_call_arguments.done" }
                    .getString("arguments")
                assertEquals("function_call", item.getString("type"))
                Triple(item.getString("call_id"), item.getString("name"), JSONObject(args))
            }
            MockApi.GoogleGenerativeAi -> {
                val parts = o.last().getJSONArray("candidates").getJSONObject(0)
                    .getJSONObject("content").getJSONArray("parts")
                val call = parts.getJSONObject(0).getJSONObject("functionCall")
                Triple(call.getString("id"), call.getString("name"), call.getJSONObject("args"))
            }
        }
    }

    @Test
    fun text_and_tool_call_per_api() {
        val input = JSONObject().put("path", "/files/a.md").put("n", 3)
        for (api in MockApi.values()) {
            val text = api.text("Hello <there> \"q\" é", "m1")
            assertEquals(api.name, "Hello <there> \"q\" é", textOf(api, text))
            val (id, name, args) = callOf(api, api.toolCall("toolu_c7", "write", input, "m1"))
            assertEquals(api.name, "toolu_c7", id)
            assertEquals(api.name, "write", name)
            assertEquals(api.name, input.toString(), args.toString())
            assertTrue(api.name, text.endsWith("\n\n"))
        }
        val ant = events(MockApi.AnthropicMessages.text("x", "m1")).map { it.first }
        assertEquals(
            listOf("message_start", "content_block_start", "content_block_delta", "content_block_stop", "message_delta", "message_stop"),
            ant,
        )
        assertTrue(MockApi.OpenAiCompletions.text("x", "m1").endsWith("data: [DONE]\n\n"))
        assertEquals("response.completed", events(MockApi.OpenAiResponses.text("x", "m1")).last().first)
        val google = objs(MockApi.GoogleGenerativeAi.text("x", "m1")).last()
        assertEquals("STOP", google.getJSONArray("candidates").getJSONObject(0).getString("finishReason"))
        // The model name travels in the stream.
        assertTrue(MockApi.AnthropicMessages.text("x", "m1").contains("\"m1\""))
        assertTrue(MockApi.OpenAiCompletions.text("x", "m1").contains("\"m1\""))
    }

    @Test
    fun text_deltas_are_found_for_the_stall() {
        for (api in MockApi.values()) {
            val events = api.text("Hi", "m").split("\n\n").filter { it.isNotBlank() }
            assertEquals(api.name, 1, events.count { api.hasTextDelta(it) })
            assertTrue(api.name, events.none { api.hasTextDelta(it) && !it.contains("Hi") })
            val call = api.toolCall("c", "t", JSONObject(), "m").split("\n\n")
            assertEquals(api.name, 0, call.count { api.hasTextDelta(it) })
        }
    }

    @Test
    fun auth_shapes() {
        fun h(vararg p: Pair<String, String>) = mapOf(*p)
        val right = mapOf(
            MockApi.AnthropicMessages to ("x-api-key" to "test-key"),
            MockApi.OpenAiCompletions to ("authorization" to "Bearer test-key"),
            MockApi.OpenAiResponses to ("authorization" to "Bearer test-key"),
            MockApi.MistralConversations to ("authorization" to "Bearer test-key"),
            MockApi.GoogleGenerativeAi to ("x-goog-api-key" to "test-key"),
        )
        for ((api, ok) in right) {
            assertEquals(api.name, "ok", api.auth(h(ok, "content-type" to "application/json")))
            assertEquals(api.name, "none", api.auth(h("content-type" to "application/json")))
            assertEquals(api.name, "wrong", api.auth(h(ok.first to ok.second.replace("test-key", "other"))))
            // Another API's slot, even with the right key, is the wrong header.
            for ((_, o) in right) if (o.first != ok.first) assertEquals(api.name, "wrong", api.auth(h(o)))
        }
        assertEquals("wrong", MockApi.OpenAiCompletions.auth(h("authorization" to "test-key")))
        assertEquals("wrong", MockApi.OpenAiCompletions.auth(h("authorization" to "Basic test-key")))
        assertEquals("wrong", MockApi.OpenAiCompletions.auth(h("authorization" to "Bearer test-key2")))
        // OpenRouter-style: both slots sent; the request's own API decides.
        val both = h("x-api-key" to "test-key", "authorization" to "Bearer other")
        assertEquals("ok", MockApi.AnthropicMessages.auth(both))
        assertEquals("wrong", MockApi.OpenAiCompletions.auth(both))
    }
}
