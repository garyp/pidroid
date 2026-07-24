// tauri-plugin-local-llm — LiteRT-LM adapter.
//
// Deliberately free of Tauri types: this file only knows the Android SDK,
// kotlinx.coroutines, Gson and com.google.ai.edge.litertlm. LocalLlmPlugin.kt is
// the only place that touches Invoke/Channel/JSObject, which keeps this class
// unit-testable in isolation and keeps the plugin extractable to its own repo.
//
// Every LiteRT-LM symbol used here was read from google-ai-edge/LiteRT-LM at tag
// v0.14.0 (kotlin/java/com/google/ai/edge/litertlm/{Engine,Config,Conversation,
// Message,Tool,JsonConverters,LiteRtLmJniException}.kt) and cross-checked
// against the published litertlm-android:0.14.0 AAR's classes.jar with `javap`.
package app.pidroid.plugins.localllm

import android.content.Context
import android.util.Log
import com.google.ai.edge.litertlm.Backend
import com.google.ai.edge.litertlm.Content
import com.google.ai.edge.litertlm.Contents
import com.google.ai.edge.litertlm.Conversation
import com.google.ai.edge.litertlm.ConversationConfig
import com.google.ai.edge.litertlm.Engine
import com.google.ai.edge.litertlm.EngineConfig
import com.google.ai.edge.litertlm.ExperimentalApi
import com.google.ai.edge.litertlm.ExperimentalFlags
import com.google.ai.edge.litertlm.Message
import com.google.ai.edge.litertlm.OpenApiTool
import com.google.ai.edge.litertlm.SamplerConfig
import com.google.ai.edge.litertlm.ToolCall
import com.google.ai.edge.litertlm.tool
import com.google.gson.GsonBuilder
import com.google.gson.JsonElement
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

// ---------------------------------------------------------------------------
// Host-side mirrors of the frozen wire shapes (src/models.rs + guest-js).
// Plain data classes so this file stays Tauri-free; LocalLlmPlugin.kt maps its
// @InvokeArg types onto these.
// ---------------------------------------------------------------------------

/** One entry of pi-ai's serialized history. `role` is "user"|"assistant"|"toolResult". */
data class HostMessage(
    val role: String,
    val text: String? = null,
    val toolCallId: String? = null,
    val toolName: String? = null,
    val argsJson: String? = null,
    val resultJson: String? = null,
)

/** A JSON-schema tool declaration, as pi-ai emits it. */
data class HostToolDecl(
    val name: String,
    val description: String,
    val parametersJsonSchema: String,
)

/**
 * One `generate` request.
 *
 * [maxTokens] is accepted for wire compatibility and then **ignored**:
 * LiteRT-LM 0.14.0 has no per-request output-token cap. `EngineConfig`'s
 * `maxNumTokens` is the whole KV-cache size, fixed at engine-creation time, and
 * `SamplerConfig` exposes only topK/topP/temperature/seed — so there is nothing
 * to map it onto without inventing an API. See the plugin README.
 */
data class HostRequest(
    val requestId: String,
    val messages: List<HostMessage>,
    val systemPrompt: String? = null,
    val tools: List<HostToolDecl> = emptyList(),
    val maxTokens: Int? = null,
    val temperature: Double? = null,
)

/** The five streamed wire events, pre-serialization. */
sealed class HostEvent {
    data class TextDelta(val text: String) : HostEvent()

    /** Named ...Event to avoid colliding with LiteRT-LM's own `ToolCall`. */
    data class ToolCallEvent(val id: String, val name: String, val argsJson: String) : HostEvent()

    data class Usage(val promptTokens: Int, val completionTokens: Int) : HostEvent()

    object Done : HostEvent()

    data class Error(val message: String) : HostEvent()
}

/** Snapshot for the `status` command. */
data class HostStatus(
    val loaded: Boolean,
    val modelPath: String?,
    val activeBackend: String?,
)

/**
 * Owns the LiteRT-LM [Engine], exactly one live [Conversation], and the record
 * of which wire messages that conversation has already ingested.
 *
 * All state-mutating entry points ([load], [generate], [unload]) serialize on
 * [lock]: a `Conversation` holds a native KV cache and cannot service two
 * generations at once, and swapping the engine underneath a running generation
 * would use-after-free the native handle. [requestNativeCancel] and [status]
 * deliberately do *not* take the lock — they must stay responsive while a
 * generation holds it, so the fields they read are `@Volatile`.
 */
class LlmEngineHost(private val appContext: Context) {

    private val lock = Mutex()

    @Volatile private var engine: Engine? = null
    @Volatile private var conversation: Conversation? = null
    @Volatile private var modelPathValue: String? = null
    @Volatile private var activeBackendValue: String? = null

    /**
     * The request currently being generated, or null. Read without [lock] by
     * [requestNativeCancel] so a cancel cannot be blocked by the generation it
     * is trying to stop.
     */
    @Volatile private var activeRequestId: String? = null

    /**
     * The prefix of the wire history that [conversation]'s KV cache already
     * holds. See [IngestedEntry] for why some entries are positional rather
     * than content-keyed.
     */
    private var ingested: List<IngestedEntry> = emptyList()

    /**
     * The [ConversationConfig] inputs baked into [conversation]. A change to any
     * of them (system prompt, tool set, sampling) cannot be applied to a live
     * conversation, so it forces a rebuild even when the history still matches.
     */
    private var signature: ConversationSignature? = null

    // serializeNulls: a tool argument explicitly set to null must survive the
    // trip to pi-ai as `null`, not vanish from the object.
    private val gson = GsonBuilder().serializeNulls().create()

    // -----------------------------------------------------------------------
    // load / unload / status / cancel
    // -----------------------------------------------------------------------

    /**
     * Creates and initializes the engine, trying backends in order and
     * returning the one that actually came up.
     *
     * `"auto"` means npu → gpu → cpu. Each attempt gets a *fresh* [Engine]
     * because `Engine.initialize()` throws `IllegalStateException` when called
     * on an already-initialized instance and leaves `handle == null` when it
     * fails, so a failed instance can neither be retried nor closed
     * (`Engine.close()` itself throws when not initialized — hence the
     * `isInitialized()` guard below). Engine.kt, v0.14.0.
     *
     * Blocking and slow (upstream documents up to ~10 s); callers must not run
     * it on the main thread.
     */
    suspend fun load(modelPath: String, backend: String, cacheDir: String?): String = lock.withLock {
        unloadLocked()

        val requested = backend.lowercase()
        val order = when (requested) {
            "auto" -> listOf(BACKEND_NPU, BACKEND_GPU, BACKEND_CPU)
            BACKEND_NPU, BACKEND_GPU, BACKEND_CPU -> listOf(requested)
            else -> throw IllegalArgumentException(
                "unknown backend \"$backend\" (expected auto|npu|gpu|cpu)"
            )
        }

        var lastError: Throwable? = null
        for (candidateBackend in order) {
            val candidate = Engine(engineConfig(modelPath, candidateBackend, cacheDir))
            try {
                candidate.initialize()
            } catch (t: Throwable) {
                lastError = t
                Log.w(TAG, "backend \"$candidateBackend\" failed to initialize", t)
                // Defensive: initialize() only assigns the handle on success, so
                // this is expected to be false — but closing an initialized
                // engine we are about to drop is the difference between a clean
                // retry and a leaked native engine.
                if (candidate.isInitialized()) {
                    runCatching { candidate.close() }
                }
                continue
            }
            engine = candidate
            activeBackendValue = candidateBackend
            modelPathValue = modelPath
            return@withLock candidateBackend
        }

        throw lastError ?: IllegalStateException("no LiteRT-LM backend could be initialized")
    }

    suspend fun unload() = lock.withLock { unloadLocked() }

    /** Lock-free by design — `status` must answer while a generation is running. */
    fun status(): HostStatus = HostStatus(
        loaded = engine != null,
        modelPath = modelPathValue,
        activeBackend = activeBackendValue,
    )

    /**
     * Asks the native layer to abandon the in-flight generation, but only if it
     * is the one identified by [requestId].
     *
     * The id check matters: generations are serialized on [lock], so cancelling
     * a request that is still *queued* must not interrupt the unrelated one that
     * happens to be running. Cancelling that queued request's `Job` is enough.
     *
     * Intentionally lock-free: the generation coroutine holds [lock] for its
     * whole duration, so anything that waits for the lock cannot cancel it.
     * `Conversation.cancelProcess()` is the upstream-sanctioned way to interrupt
     * a running `sendMessageAsync` (Conversation.kt, v0.14.0); it surfaces to
     * the collector as a `CancellationException` because
     * `JniMessageCallbackImpl.onError` maps native status code 1
     * (`StatusCode::kCancelled`) to one.
     *
     * The caller is still expected to cancel the coroutine `Job` as well — this
     * only unblocks the native side.
     */
    fun requestNativeCancel(requestId: String) {
        if (activeRequestId != requestId) return
        requestNativeCancelAll()
    }

    /**
     * Unconditional variant of [requestNativeCancel], for teardown paths
     * ("stop whatever is running", not "stop this request").
     *
     * Cancelling only the coroutine `Job` is not enough on those paths:
     * `nativeSendMessageAsync` runs on its own native thread, so a cancelled
     * collector leaves the decode running, and the `unload()` that follows would
     * then close a `Conversation`/`Engine` the native side is still using.
     */
    fun requestNativeCancelAll() {
        val active = conversation ?: return
        if (!active.isAlive) return
        runCatching { active.cancelProcess() }
            .onFailure { Log.w(TAG, "cancelProcess() failed", it) }
    }

    private fun unloadLocked() {
        discardConversationLocked()
        engine?.let { existing ->
            if (existing.isInitialized()) {
                runCatching { existing.close() }
                    .onFailure { Log.w(TAG, "Engine.close() failed", it) }
            }
        }
        engine = null
        activeBackendValue = null
        modelPathValue = null
    }

    private fun discardConversationLocked() {
        conversation?.let { existing ->
            if (existing.isAlive) {
                runCatching { existing.close() }
                    .onFailure { Log.w(TAG, "Conversation.close() failed", it) }
            }
        }
        conversation = null
        ingested = emptyList()
        signature = null
    }

    // -----------------------------------------------------------------------
    // generate
    // -----------------------------------------------------------------------

    /**
     * Runs one generation, pushing [HostEvent]s to [emit] as they arrive.
     *
     * Terminates the stream itself for the success and failure paths
     * ([HostEvent.Done] / [HostEvent.Error]). Cancellation is *not* terminated
     * here: the `CancellationException` is rethrown so the caller's `Job`
     * completes as cancelled, and LocalLlmPlugin emits the terminal event —
     * that keeps the "cancelled before we even acquired the lock" case (where
     * this body never runs) from silently leaving the channel without one.
     *
     * [emit] is called from whichever thread the flow collects on and must be
     * cheap and non-suspending.
     */
    suspend fun generate(request: HostRequest, emit: (HostEvent) -> Unit): Unit = lock.withLock {
        activeRequestId = request.requestId
        try {
            runGeneration(request, emit)
        } catch (cancelled: CancellationException) {
            // LiteRT-LM does not roll the conversation's internal state back on
            // cancel (upstream b/450903294, noted on Conversation.cancelProcess),
            // so its KV cache no longer corresponds to any prefix we can
            // describe. Throw it away and let the next request replay.
            discardConversationLocked()
            throw cancelled
        } catch (t: Throwable) {
            // Same reasoning: a failed generation leaves indeterminate KV state.
            discardConversationLocked()
            emit(HostEvent.Error(describe(t)))
        } finally {
            activeRequestId = null
        }
    }

    private suspend fun runGeneration(request: HostRequest, emit: (HostEvent) -> Unit) {
        val activeEngine = engine
            ?: throw IllegalStateException("no model loaded — call loadModel first")
        require(request.messages.isNotEmpty()) { "generate called with an empty message list" }

        // Built once and reused for both the config and the signature so the two
        // can never disagree about what the conversation was created with.
        val toolDescriptions = request.tools.map { openApiDescription(it) }
        val wanted = ConversationSignature(
            systemPrompt = request.systemPrompt,
            toolDescriptions = toolDescriptions,
            temperature = request.temperature,
        )

        val plan = appendPlan(request.messages, wanted)
            ?: rebuildPlan(activeEngine, request, toolDescriptions, wanted)

        val active = conversation
            ?: throw IllegalStateException("conversation missing after planning")

        val tokensBefore = runCatching { active.getTokenCount() }.getOrNull()
        var toolCallSeq = 0

        active.sendMessageAsync(plan.outgoing).collect { chunk ->
            // Upstream's jsonToMessage keeps only Content.Text entries, so this
            // filter is exhaustive in practice; written defensively anyway
            // because Content is a sealed hierarchy that may grow.
            for (content in chunk.contents.contents) {
                if (content is Content.Text && content.text.isNotEmpty()) {
                    emit(HostEvent.TextDelta(content.text))
                }
            }
            // Non-empty only because the conversation was created with
            // automaticToolCalling = false; otherwise LiteRT-LM would execute
            // the tool itself and never surface the call.
            for (call in chunk.toolCalls) {
                emit(
                    HostEvent.ToolCallEvent(
                        // LiteRT-LM's ToolCall carries no id (Message.kt:
                        // `data class ToolCall(name, arguments)`), so the wire's
                        // required `id` is synthesized. Stable and unique within
                        // a request, which is all the caller needs to correlate
                        // its toolResult back.
                        id = "${request.requestId}:${toolCallSeq++}",
                        name = call.name,
                        argsJson = gson.toJson(call.arguments),
                    )
                )
            }
        }

        // Commit only on success. `plan.ingestedAfterSend` describes what we
        // *fed* the engine; the engine also appended its own answer, which the
        // caller will send back as an assistant message next turn — hence the
        // trailing marker.
        ingested = plan.ingestedAfterSend + IngestedEntry.EngineTurn
        emitUsage(active, tokensBefore, emit)
        emit(HostEvent.Done)
    }

    // -----------------------------------------------------------------------
    // Conversation-state mapping (prefix / delta)
    // -----------------------------------------------------------------------

    /** The single [Message] to send plus the ingested-prefix it implies. */
    private class SendPlan(
        val outgoing: Message,
        val ingestedAfterSend: List<IngestedEntry>,
    )

    /**
     * One position in the history that [conversation] has ingested.
     *
     * Caller-supplied messages are matched by content ([Exact]). The engine's
     * *own* replies cannot be: after a generation the model's answer is in the
     * KV cache, but the caller re-serializes it into the next request's history
     * and we have no guarantee of a byte-identical round-trip (whitespace, or
     * how many wire messages one multi-tool-call turn becomes). Matching those
     * positions by role only ([EngineTurn]) keeps the fast path working for the
     * normal agentic loop; anything that does not line up simply fails the
     * prefix test and falls back to a full replay, which is correct.
     */
    private sealed class IngestedEntry {
        data class Exact(val key: String) : IngestedEntry()
        object EngineTurn : IngestedEntry()
    }

    private data class ConversationSignature(
        val systemPrompt: String?,
        val toolDescriptions: List<String>,
        val temperature: Double?,
    )

    /**
     * Fast path: reuse the live conversation and send only what is new.
     *
     * Walks the ingested prefix against [messages] with two cursors rather than
     * one shared index, because the two are not necessarily the same length: an
     * [IngestedEntry.EngineTurn] consumes *all* consecutive assistant messages at
     * its position, since one engine turn can come back re-serialized as several
     * wire messages — the flat `LlmMessage` shape carries at most one tool call,
     * so a turn with parallel tool calls arrives as one assistant message per
     * call. Matching them one-for-one would push every parallel-tool-call turn
     * onto the slow path for no reason.
     *
     * Returns null — meaning "rebuild" — if there is no live conversation, if it
     * was built from a different config, if [messages] is not an extension of the
     * ingested prefix, if it adds nothing new, or if the delta is not expressible
     * as a single send.
     */
    private fun appendPlan(messages: List<HostMessage>, wanted: ConversationSignature): SendPlan? {
        if (conversation?.isAlive != true) return null
        if (signature != wanted) return null

        val keys = messages.map { messageKey(it) }
        var cursor = 0
        for (entry in ingested) {
            if (cursor >= messages.size) return null
            when (entry) {
                is IngestedEntry.Exact -> {
                    if (entry.key != keys[cursor]) return null
                    cursor++
                }
                is IngestedEntry.EngineTurn -> {
                    if (messages[cursor].role != ROLE_ASSISTANT) return null
                    do {
                        cursor++
                    } while (cursor < messages.size && messages[cursor].role == ROLE_ASSISTANT)
                }
            }
        }
        if (cursor >= messages.size) return null

        val delta = messages.subList(cursor, messages.size)
        val outgoing = outgoingMessage(delta) ?: return null
        return SendPlan(
            outgoing = outgoing,
            ingestedAfterSend = ingested + delta.map { IngestedEntry.Exact(messageKey(it)) },
        )
    }

    /**
     * Correctness fallback: tear the conversation down and replay the whole
     * history.
     *
     * Everything but the final message goes in as
     * `ConversationConfig.initialMessages`, which the engine prefills *without*
     * generating; the final message is the one that gets sent. `Conversation` has
     * no append-only entry point — `sendMessage*` is its only way to add a turn
     * and it always generates. (`Session.runPrefill` does append without
     * generating, but `Session` is the raw API: no prompt templating, no roles
     * and no tool support, so it cannot host a tool-calling agent loop.)
     *
     * Mutates [conversation]/[signature]/[ingested]; a caller that then fails
     * must `discardConversationLocked()`, which `generate` does on every
     * non-success path.
     */
    private fun rebuildPlan(
        activeEngine: Engine,
        request: HostRequest,
        toolDescriptions: List<String>,
        wanted: ConversationSignature,
    ): SendPlan {
        val history = request.messages.dropLast(1)
        val last = request.messages.last()
        val outgoing = outgoingMessage(listOf(last))
            ?: throw IllegalArgumentException(
                "cannot generate from a history whose last message has role \"${last.role}\""
            )

        discardConversationLocked()
        conversation = activeEngine.createConversation(
            conversationConfig(request, toolDescriptions, history)
        )
        signature = wanted

        val replayed = history.map { IngestedEntry.Exact(messageKey(it)) }
        return SendPlan(
            outgoing = outgoing,
            ingestedAfterSend = replayed + IngestedEntry.Exact(messageKey(last)),
        )
    }

    /**
     * Collapses a delta into the single [Message] that will be sent, or null if
     * it cannot be expressed as one send (in which case the caller rebuilds).
     *
     * Only two shapes are sendable, and they are the two the agentic loop
     * actually produces:
     *  - one new user turn;
     *  - one or more tool results, which upstream's manual-tool-calling example
     *    combines into a single `Message.tool(Contents.of(toolResponses))` —
     *    that is also what makes parallel tool calls work.
     */
    private fun outgoingMessage(delta: List<HostMessage>): Message? {
        if (delta.isEmpty()) return null
        if (delta.all { it.role == ROLE_TOOL_RESULT }) {
            return Message.tool(Contents.of(delta.map { toolResponse(it) }))
        }
        val single = delta.singleOrNull() ?: return null
        return if (single.role == ROLE_USER) {
            Message.user(Contents.of(textContents(single)))
        } else {
            null
        }
    }

    /**
     * Identity of one wire message, compact enough to keep for a whole session.
     *
     * Length is folded in alongside `hashCode()` because a 32-bit hash alone is
     * a thin guarantee, and the cost of a collision here is real (a wrongly
     * reused KV cache, i.e. a silently wrong answer) while the cost of a false
     * mismatch is only a replay.
     */
    private fun messageKey(message: HostMessage): String {
        val body = buildString {
            append(message.role).append(SEP)
            append(message.text.orEmpty()).append(SEP)
            append(message.toolCallId.orEmpty()).append(SEP)
            append(message.toolName.orEmpty()).append(SEP)
            append(message.argsJson.orEmpty()).append(SEP)
            append(message.resultJson.orEmpty())
        }
        return "${message.role}:${body.length}:${body.hashCode()}"
    }

    // -----------------------------------------------------------------------
    // Wire → LiteRT-LM conversions
    // -----------------------------------------------------------------------

    private fun engineConfig(modelPath: String, backend: String, cacheDir: String?) = EngineConfig(
        modelPath = modelPath,
        backend = when (backend) {
            // Upstream: "On Android, for apps with built-in NPU libraries ...
            // set it to Context.applicationInfo.nativeLibraryDir" (Config.kt).
            BACKEND_NPU -> Backend.NPU(nativeLibraryDir = appContext.applicationInfo.nativeLibraryDir)
            BACKEND_GPU -> Backend.GPU()
            else -> Backend.CPU()
        },
        // null means "use the directory of modelPath", which is writable for
        // downloader-provided models — so passing the wire value straight
        // through is safe either way.
        cacheDir = cacheDir,
    )

    @OptIn(ExperimentalApi::class)
    private fun conversationConfig(
        request: HostRequest,
        toolDescriptions: List<String>,
        history: List<HostMessage>,
    ): ConversationConfig {
        // Constrained decoding is LiteRT-LM's mechanism for making a small model
        // emit *parseable* tool calls ("primarily used for function calling",
        // ExperimentalFlags.kt) and it defaults to false. It is read only when a
        // Conversation is created, so setting it here takes effect for the
        // createConversation() call that follows. Set on every rebuild rather
        // than once at startup so its value always matches this request.
        //
        // Experimental upstream API: if tool calls misbehave on-device this is
        // the first knob to try flipping.
        ExperimentalFlags.enableConversationConstrainedDecoding = toolDescriptions.isNotEmpty()

        return ConversationConfig(
            systemInstruction = request.systemPrompt
                ?.takeIf { it.isNotEmpty() }
                ?.let { Contents.of(it) },
            initialMessages = history.map { historyMessage(it) },
            tools = toolDescriptions.map { tool(openApiTool(it)) },
            samplerConfig = samplerConfig(request.temperature),
            // pi-ai executes tools; LiteRT-LM must hand the calls back instead
            // of running them (its OpenApiTool.execute is never invoked when
            // this is false — see Conversation.JniMessageCallbackImpl.onMessage).
            automaticToolCalling = false,
        )
    }

    /**
     * LiteRT-LM exposes temperature only inside [SamplerConfig], whose `topK`
     * and `topP` have no defaults — so honouring `temperature` necessarily pins
     * those two as well, overriding whatever the model's own metadata would have
     * used. When the request omits temperature we pass `null` and keep the
     * engine defaults entirely.
     *
     * `temperature` is coerced non-negative because `SamplerConfig`'s `init`
     * block `require`s that and would otherwise turn a bad wire value into a
     * failed generation.
     */
    private fun samplerConfig(temperature: Double?): SamplerConfig? = temperature?.let {
        SamplerConfig(
            topK = DEFAULT_TOP_K,
            topP = DEFAULT_TOP_P,
            temperature = it.coerceAtLeast(0.0),
        )
    }

    /** A history entry replayed via `ConversationConfig.initialMessages`. */
    private fun historyMessage(message: HostMessage): Message = when (message.role) {
        ROLE_ASSISTANT -> Message.model(
            contents = Contents.of(textContents(message)),
            toolCalls = message.toolName
                ?.let { listOf(ToolCall(it, argumentsMap(message.argsJson))) }
                .orEmpty(),
        )
        ROLE_TOOL_RESULT -> Message.tool(Contents.of(toolResponse(message)))
        // "user" and anything unrecognized: the safe default is a user turn.
        else -> Message.user(Contents.of(textContents(message)))
    }

    private fun textContents(message: HostMessage): List<Content> =
        message.text?.takeIf { it.isNotEmpty() }?.let { listOf(Content.Text(it)) }.orEmpty()

    /**
     * `Content.ToolResponse(name, response: Any?)`; the response is serialized
     * by upstream's internal `Any?.toJsonElement()`, which passes a Gson
     * [JsonElement] through untouched (JsonConverters.kt). Handing it the parsed
     * element therefore reproduces pi-ai's JSON exactly — whereas handing it the
     * raw string would embed the whole result as one escaped JSON string.
     * Unparseable input falls back to that string form rather than failing.
     */
    private fun toolResponse(message: HostMessage): Content.ToolResponse =
        Content.ToolResponse(
            name = message.toolName.orEmpty(),
            response = parseJsonOrRaw(message.resultJson),
        )

    /**
     * Values are left as Gson [JsonElement]s for the same passthrough reason as
     * [toolResponse] — decoding them to Kotlin natives first would rewrite
     * integers as doubles (`1` → `1.0`) in replayed tool-call arguments.
     */
    private fun argumentsMap(argsJson: String?): Map<String, Any?> {
        val parsed = parseJson(argsJson) ?: return emptyMap()
        if (!parsed.isJsonObject) return emptyMap()
        return parsed.asJsonObject.entrySet().associate { (key, value) -> key to value as Any? }
    }

    private fun parseJsonOrRaw(json: String?): Any? = parseJson(json) ?: json

    private fun parseJson(json: String?): JsonElement? {
        if (json.isNullOrBlank()) return null
        return runCatching { JsonParser.parseString(json) }.getOrNull()?.takeIf { !it.isJsonNull }
    }

    /**
     * Renders one tool declaration into the JSON string `OpenApiTool` expects: a
     * top-level object with `name`, optional `description` and optional
     * `parameters` (Tool.kt's `getToolDescriptionJsonString` contract).
     *
     * `tool(openApiTool)` parses this eagerly inside `createConversation` and
     * throws `ToolException` if it is not an object with a string `name`, so an
     * unparseable schema is normalized to an empty object here rather than being
     * allowed to fail the whole conversation.
     *
     * Note the name reaches the model verbatim: upstream's camel→snake
     * conversion applies only to the reflection-based `ToolSet` path, never to
     * `OpenApiTool`.
     */
    private fun openApiDescription(decl: HostToolDecl): String {
        val parameters = parseJson(decl.parametersJsonSchema)
            ?.takeIf { it.isJsonObject }
            ?.asJsonObject
            ?: JsonObject().apply { addProperty("type", "object") }
        return JsonObject().apply {
            addProperty("name", decl.name)
            addProperty("description", decl.description)
            add("parameters", parameters)
        }.toString()
    }

    private fun openApiTool(description: String): OpenApiTool = object : OpenApiTool {
        override fun getToolDescriptionJsonString(): String = description

        override fun execute(paramsJsonString: String): String =
            // Unreachable: automaticToolCalling is false, so LiteRT-LM hands
            // tool calls to us instead of executing them. Loud rather than
            // silent so a future config change cannot quietly start feeding the
            // model empty tool results.
            throw IllegalStateException(
                "OpenApiTool.execute must not be called: tools are executed by the caller"
            )
    }

    /**
     * Best-effort token accounting.
     *
     * LiteRT-LM 0.14.0 has no public per-request usage API.
     * `Conversation.getTokenCount()` returns the conversation's *cumulative* KV
     * cache size (prefill + decode), so the difference across a generation
     * covers this turn's prompt prefill *plus* its decode and cannot be split
     * further. What we report is therefore:
     *   promptTokens     = context size entering the turn
     *   completionTokens = everything the turn added
     *
     * The exact split exists as `BenchmarkInfo.lastPrefillTokenCount` /
     * `lastDecodeTokenCount` via `Conversation.getBenchmarkInfo()`, but only if
     * `ExperimentalFlags.enableBenchmark` was set before the engine was created
     * — an experimental flag with unmeasured inference overhead, which is not a
     * trade worth making for a telemetry event. Revisit if the numbers matter.
     *
     * Emits nothing at all rather than guessing when the count is unavailable.
     */
    private fun emitUsage(active: Conversation, before: Int?, emit: (HostEvent) -> Unit) {
        if (before == null) return
        val after = runCatching { active.getTokenCount() }.getOrNull() ?: return
        emit(
            HostEvent.Usage(
                promptTokens = before,
                completionTokens = (after - before).coerceAtLeast(0),
            )
        )
    }

    private fun describe(t: Throwable): String =
        t.message?.takeIf { it.isNotBlank() } ?: t.javaClass.name

    companion object {
        private const val TAG = "LocalLlm"

        const val ROLE_USER = "user"
        const val ROLE_ASSISTANT = "assistant"
        const val ROLE_TOOL_RESULT = "toolResult"

        private const val BACKEND_NPU = "npu"
        private const val BACKEND_GPU = "gpu"
        private const val BACKEND_CPU = "cpu"

        /**
         * Field separator for [messageKey]. U+0001 cannot appear in JSON string
         * payloads unescaped, so it cannot be forged by message content.
         */
        private const val SEP = '\u0001'

        // Only used when the request specifies a temperature — see samplerConfig.
        private const val DEFAULT_TOP_K = 40
        private const val DEFAULT_TOP_P = 0.95
    }
}
