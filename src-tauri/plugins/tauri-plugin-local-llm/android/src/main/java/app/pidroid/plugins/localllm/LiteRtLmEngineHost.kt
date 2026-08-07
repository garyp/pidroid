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
//
// [Capabilities] (Task 4b) was read the same way but from a decompiled
// classes.jar only (`javap -v -p com/google/ai/edge/litertlm/Capabilities.class`
// against the 0.14.0 AAR) — its .kt source was not available in this task's
// sandbox. `javap` confirms it is the PUBLIC wrapper around
// `LiteRtLmJni.nativeCreateCapabilities`/`nativeHasSpeculativeDecodingSupport`/
// `nativeDeleteCapabilities` (all `internal` on `LiteRtLmJni`, not directly
// callable from here): `public final class Capabilities implements
// AutoCloseable` with `public Capabilities(String modelPath)`, `public final
// boolean hasSpeculativeDecodingSupport()` and `public void close()`. It
// carries no `@ExperimentalApi` annotation (unlike [ExperimentalFlags]), so no
// `@OptIn` is needed to use it.
package app.pidroid.plugins.localllm

import android.content.Context
import android.content.pm.ApplicationInfo
import android.util.Log
import com.google.ai.edge.litertlm.Backend
import com.google.ai.edge.litertlm.Capabilities
import com.google.ai.edge.litertlm.Content
import com.google.ai.edge.litertlm.Contents
import com.google.ai.edge.litertlm.Conversation
import com.google.ai.edge.litertlm.ConversationConfig
import com.google.ai.edge.litertlm.Engine
import com.google.ai.edge.litertlm.EngineConfig
import com.google.ai.edge.litertlm.ExperimentalApi
import com.google.ai.edge.litertlm.ExperimentalFlags
import com.google.ai.edge.litertlm.LogSeverity
import com.google.ai.edge.litertlm.Message
import com.google.ai.edge.litertlm.OpenApiTool
import com.google.ai.edge.litertlm.SamplerConfig
import com.google.ai.edge.litertlm.ToolCall
import com.google.ai.edge.litertlm.tool
import com.google.gson.GsonBuilder
import com.google.gson.JsonElement
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.io.File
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
    /**
     * Value for the `enable_thinking` prompt-template variable, passed through
     * LiteRT-LM's `extraContext` (see [LiteRtLmEngineHost.extraContext]).
     *
     * Null means "say nothing", which leaves whatever default the model's own
     * template declares. That default is not "off": Qwen3's template reads
     * `{%- if not enable_thinking|default(true) %}`, so a model whose template
     * gates a thinking block on this variable **thinks by default** and only
     * stops when something explicitly passes `false`.
     */
    val enableThinking: Boolean? = null,
    /**
     * Drives [ExperimentalFlags.enableConversationConstrainedDecoding] for this
     * request's conversation: `"on"`/`"off"` force it, anything else (including
     * null) keeps the host heuristic — on iff the request declares tools.
     *
     * A knob rather than a constant because upstream's own default is `false`
     * and it is marked experimental, so "constrained decoding improves tool
     * calls" is a hypothesis this host cannot verify for a given model. Being
     * request-scoped lets it be A/B'd on-device without a rebuild.
     */
    val constrainedDecoding: String? = null,
)

/** The streamed wire events, pre-serialization. */
sealed class HostEvent {
    data class TextDelta(val text: String) : HostEvent()

    /**
     * A delta of the model's thinking (reasoning) content, read from
     * LiteRT-LM's separate "thought" [Message.channels] entry rather than the
     * answer [Content.Text]. Only artifacts whose embedded chat template routes
     * reasoning into a channel (a jinja-preserving conversion) populate that
     * channel; artifacts that inline `<think>…</think>` as answer text surface
     * it as [TextDelta] and the JS-side scanner splits it out instead.
     */
    data class ThinkingDelta(val text: String) : HostEvent()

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
    /**
     * Whether the currently-loaded model file carries an MTP (multi-token
     * prediction) head, per [Capabilities.hasSpeculativeDecodingSupport].
     * Null when no model is loaded, or when the introspection itself failed
     * (best-effort — see [LiteRtLmEngineHost.probeSpeculativeDecodingSupport]).
     */
    val supportsSpeculativeDecoding: Boolean? = null,
)

/** Result of [LiteRtLmEngineHost.load]. */
data class LoadResult(
    val activeBackend: String,
    val supportsSpeculativeDecoding: Boolean?,
)

/**
 * Owns the LiteRT-LM [Engine], exactly one live [Conversation], and the record
 * of which wire messages that conversation has already ingested.
 *
 * All state-mutating entry points ([load], [generate], [unload]) serialize on
 * [lock]: a `Conversation` holds a native KV cache and cannot service two
 * generations at once, and swapping the engine underneath a running generation
 * would use-after-free the native handle. [captureNativeCancel] and [status]
 * deliberately do *not* take the lock — they must stay responsive while a
 * generation holds it, so the fields they read are `@Volatile`.
 */
class LiteRtLmEngineHost(private val appContext: Context) {

    private val lock = Mutex()

    /**
     * Guards the *native lifecycle* JNI calls — `Conversation.cancelProcess()`,
     * `Conversation.close()`, `Engine.close()` — against each other.
     *
     * [lock] cannot do this job: cancellation is deliberately lock-free (it must
     * not queue behind the generation it is stopping), so the cancel closure
     * runs concurrently with the cancelled generation's own teardown. Without a
     * second, non-suspending mutex the two interleave as
     * `isAlive` → (other thread closes) → `nativeConversationCancelProcess` on a
     * freed handle: `Conversation.close()`'s `compareAndSet` makes the *Kotlin*
     * state transition atomic, but nothing stops a `cancelProcess()` that already
     * passed `checkIsAlive()` from reaching JNI afterwards.
     *
     * A plain monitor rather than a coroutine mutex because it must be takeable
     * from the cancel closure, which is a normal (non-suspending) function.
     * Lock ordering is one-way — [lock] holders may take this monitor, never the
     * reverse — so the two cannot deadlock.
     *
     * **How long it can be held is unmeasured, and is not "short".** Each critical
     * section is a single JNI call, but that call is a native *destructor*:
     * `nativeDeleteConversation` may or may not wait for an in-flight decode
     * (undocumented upstream — see the plugin's task report, risk #2b), and
     * `nativeDeleteEngine` frees a multi-hundred-megabyte resident model. So a
     * thread that waits on this monitor can be parked for an unknown,
     * potentially very visible interval. **Never wait on it from the Android
     * main/UI thread** — that is an ANR, on precisely the "stop" path the
     * lock-free cancel design exists to keep responsive.
     */
    private val nativeLifecycle = Any()

    @Volatile private var engine: Engine? = null
    @Volatile private var conversation: Conversation? = null
    @Volatile private var modelPathValue: String? = null
    @Volatile private var activeBackendValue: String? = null
    @Volatile private var supportsSpeculativeDecodingValue: Boolean? = null

    /**
     * The request currently being generated, or null. Read without [lock] by
     * [captureNativeCancel] so a cancel cannot be blocked by the generation it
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
     * **Not atomic.** The previously loaded model is unloaded up front, before the
     * first attempt, so a `load` that fails on *every* backend leaves the host
     * with no model at all rather than restoring the old one — `status()` will
     * report `loaded = false` after a failed load that followed a successful one.
     * Callers must treat a `load` rejection as "there is now no model", not as
     * "nothing changed". Unloading first is deliberate: two engines with a model
     * each resident simultaneously is the fastest route to an OOM on the devices
     * this targets.
     *
     * Blocking and slow (upstream documents up to ~10 s); callers must not run
     * it on the main thread.
     *
     * @param speculativeDecoding `"auto"` (default, when null) leaves
     *   [ExperimentalFlags.enableSpeculativeDecoding] at its null "model
     *   default" — unchanged behaviour from before this parameter existed.
     *   `"on"` sets it `true`: upstream throws at `Engine.initialize()` if the
     *   model file lacks an MTP head, which would otherwise surface as this
     *   backend attempt's `lastError` — an informative early failure, not
     *   swallowed. `"off"` sets it `false`. The flag is process-global on the
     *   [ExperimentalFlags] singleton and read only when a new [Engine] is
     *   created (ExperimentalFlags.kt), exactly like
     *   [ExperimentalFlags.enableConversationConstrainedDecoding] in
     *   [conversationConfig] — so it is set immediately before *every*
     *   `candidate.initialize()` call in the backend-fallback loop below,
     *   deterministically per attempt, rather than once before the loop:
     *   nothing else in this class touches this particular flag, but setting
     *   it fresh per attempt (rather than trusting a value set once earlier)
     *   is the same discipline and costs nothing.
     *
     * **`"on"` fail-fast (fix round 1).** Whether a model file carries an MTP
     * head does not vary by backend, so with `backend = "auto"` an
     * unsupported model would otherwise make *every* candidate in
     * `npu → gpu → cpu` fail `Engine.initialize()` for the identical
     * model-dependent reason — up to 3 × the documented ~10 s init cost to
     * reach an outcome already determined before the first attempt. When
     * `speculativeDecoding == "on"`, [probeSpeculativeDecodingSupport] is
     * therefore run once *before* the backend loop; a definite `false`
     * throws immediately, before any `Engine.initialize()` call. A probe
     * failure (`null` — introspection itself broke) does **not** fail fast:
     * it falls through to the loop and lets `Engine.initialize()` remain the
     * authoritative check, so a broken `Capabilities` probe can never turn an
     * otherwise-working "on" load into a rejection.
     *
     * This still costs one *extra* `Capabilities` probe in the "on" case
     * (previously the probe only ran once, after a successful load, purely
     * for the response's `supportsSpeculativeDecoding` field) — but
     * `nativeCreateCapabilities` is documented as loading the model file
     * "for capability queries" only (`LiteRtLmJni.kt`), with no backend
     * selection, thread-pool setup or KV-cache allocation, unlike
     * `Engine.initialize()`. That doc comment is the basis for calling it
     * "plausibly cheap" relative to a doomed `Engine.initialize()`; this was
     * not independently measured on a device in this task's sandbox.
     *
     * **Assumption, stated explicitly:** the fail-fast reasoning above rests
     * on MTP support being a trait of the *model file*, independent of which
     * backend runs it — inferred because both [Capabilities] and
     * `ExperimentalFlags.enableSpeculativeDecoding` are keyed on `modelPath`,
     * never on a backend, in every vendored/decompiled signature read for
     * this plugin. The native C++ implementation itself was not inspectable
     * from this sandbox, so this is an inference from the Kotlin/JNI surface,
     * not a verified fact about the native code.
     *
     * **Why not classify the `Engine.initialize()` exception instead** (and
     * skip the rest of the backend loop on an MTP-specific failure, without
     * a separate up-front probe): `LiteRtLmJniException` (its only documented
     * throw type from the JNI layer, per `LiteRtLmJniException.kt`) is a
     * single generic `RuntimeException` carrying just a `message: String`,
     * and `ExperimentalFlags.kt`'s doc for `enableSpeculativeDecoding` says
     * only "an error will be thrown" — no distinct exception subclass, error
     * code, or documented message pattern to distinguish "model lacks MTP"
     * from any other init failure (corrupt file, OOM, unsupported backend,
     * ...). Classifying on an undocumented message substring would be a
     * guess, not a citation, so this plugin does not attempt it.
     */
    @OptIn(ExperimentalApi::class)
    suspend fun load(
        modelPath: String,
        backend: String,
        cacheDir: String?,
        speculativeDecoding: String? = null,
    ): LoadResult = lock.withLock {
        raiseNativeLogSeverityOnDebugBuilds()
        unloadLocked()

        val requested = backend.lowercase()
        val order = when (requested) {
            "auto" -> listOf(BACKEND_NPU, BACKEND_GPU, BACKEND_CPU)
            BACKEND_NPU, BACKEND_GPU, BACKEND_CPU -> listOf(requested)
            else -> throw IllegalArgumentException(
                "unknown backend \"$backend\" (expected auto|npu|gpu|cpu)"
            )
        }

        val specMode = (speculativeDecoding ?: SPEC_DECODING_AUTO).lowercase()
        val specFlag: Boolean? = when (specMode) {
            SPEC_DECODING_AUTO -> null
            SPEC_DECODING_ON -> true
            SPEC_DECODING_OFF -> false
            else -> throw IllegalArgumentException(
                "unknown speculativeDecoding \"$speculativeDecoding\" (expected auto|on|off)"
            )
        }

        // Memoized so the (potentially pre-loop, "on"-mode) fail-fast probe
        // and the post-success reporting probe never run Capabilities twice
        // for the same load() call — see this function's KDoc for why the
        // probe is cheap but still not free. `probed` distinguishes
        // "not yet run" from "ran and returned null" (Boolean? can't).
        var probed = false
        var probeResult: Boolean? = null
        fun probedSpeculativeDecodingSupport(): Boolean? {
            if (!probed) {
                probeResult = probeSpeculativeDecodingSupport(modelPath)
                probed = true
            }
            return probeResult
        }

        if (specFlag == true && probedSpeculativeDecodingSupport() == false) {
            // Fail fast, before any Engine.initialize() attempt — see this
            // function's KDoc, "'on' fail-fast (fix round 1)". A probe
            // failure (null) intentionally does NOT land here; see below.
            throw IllegalStateException(
                "model does not support speculative decoding (MTP): \"$modelPath\" " +
                    "(speculativeDecoding was \"on\" — see the plugin README's " +
                    "\"Speculative decoding (MTP)\" section)"
            )
        }

        var lastError: Throwable? = null
        for (candidateBackend in order) {
            if (candidateBackend == BACKEND_NPU && !npuDispatchLibraryPresent()) {
                // Fail fast on a definite "NPU unsupported" the same way the
                // MTP Capabilities probe above does. LiteRT resolves the vendor
                // dispatch library by *walking* nativeLibraryDir (see
                // [npuDispatchLibraryPresent]); with none bundled,
                // Engine.initialize() would spend ~10 s only to fail with an
                // unattributed native error ("No dispatch library found").
                val message =
                    "NPU dispatch library not bundled: no libLiteRtDispatch*.so in " +
                        "${appContext.applicationInfo.nativeLibraryDir}. Build with the NPU " +
                        "runtime (scripts/fetch-npu-runtime.sh) to enable the Tensor NPU. See " +
                        "docs/superpowers/specs/2026-08-03-tensor-npu-runtime-bundling-design.md."
                if (requested == BACKEND_NPU) {
                    // Explicit npu request: reject with attribution rather than
                    // surfacing a generic Engine.initialize() native failure.
                    throw IllegalStateException(message)
                }
                // backend "auto": skip NPU and fall through to gpu → cpu. Record
                // the reason so an all-backends-failed throw can still explain it,
                // though gpu/cpu attempts below will overwrite it on their own
                // failures.
                Log.i(TAG, "skipping NPU backend — $message")
                lastError = IllegalStateException(message)
                continue
            }
            val candidate = Engine(engineConfig(modelPath, candidateBackend, cacheDir))
            // Set-before-create, per attempt — see this function's KDoc.
            ExperimentalFlags.enableSpeculativeDecoding = specFlag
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
                    // Deliberately outside `nativeLifecycle`: this engine was never
                    // published to the `engine` field and owns no conversation, so
                    // no cancel can be racing it. (Noted because risk #2a's triage
                    // step is "find a close() that bypasses the monitor".)
                    runCatching { candidate.close() }
                }
                continue
            }
            engine = candidate
            activeBackendValue = candidateBackend
            modelPathValue = modelPath
            supportsSpeculativeDecodingValue = probedSpeculativeDecodingSupport()
            return@withLock LoadResult(candidateBackend, supportsSpeculativeDecodingValue)
        }

        throw lastError ?: IllegalStateException("no LiteRT-LM backend could be initialized")
    }

    /**
     * Best-effort MTP/speculative-decoding capability introspection for
     * [modelPath], via the public [Capabilities] wrapper (see this file's
     * header comment for the `javap` citation).
     *
     * [Capabilities] opens its own native handle on the model file
     * independent of any [Engine]/backend, so this can run once per
     * successful [load] regardless of which backend attempt it took. Kotlin's
     * `use {}` guarantees `close()` runs on every path — including if
     * `hasSpeculativeDecodingSupport()` itself throws — which is the same
     * pointer-lifecycle guarantee upstream's own `Engine`/`Conversation`
     * `AutoCloseable`s rely on.
     *
     * On its own this function never gates anything — it only returns an
     * observation. [load] chooses to *use* a definite `false` result to fail
     * fast when `speculativeDecoding == "on"` (fix round 1; see [load]'s
     * KDoc), but the actual pass/fail authority for `"on"` remains
     * `Engine.initialize()` via [ExperimentalFlags.enableSpeculativeDecoding]
     * — a probe failure here (this function returning null) never blocks a
     * load, it just falls through to that authoritative check. Returns null
     * (logged, never thrown) if the probe itself fails, so a broken
     * introspection can never turn a successful model load into a failure.
     */
    private fun probeSpeculativeDecodingSupport(modelPath: String): Boolean? =
        runCatching { Capabilities(modelPath).use { it.hasSpeculativeDecodingSupport() } }
            .onFailure { Log.w(TAG, "Capabilities probe failed for \"$modelPath\"", it) }
            .getOrNull()

    suspend fun unload() = lock.withLock { unloadLocked() }

    /** Lock-free by design — `status` must answer while a generation is running. */
    fun status(): HostStatus = HostStatus(
        loaded = engine != null,
        modelPath = modelPathValue,
        activeBackend = activeBackendValue,
        supportsSpeculativeDecoding = supportsSpeculativeDecodingValue,
    )

    /**
     * Two-phase native cancel: **decide now, block later.**
     *
     * Returns a closure that asks the native layer to abandon the generation that
     * is running *at the moment of this call*, or null if there is nothing to
     * cancel. Capturing is cheap and lock-free (volatile reads only), so it is
     * safe from the Android main/UI thread; the returned closure takes
     * [nativeLifecycle] and must therefore run somewhere that may block.
     *
     * The split is what makes cancellation correct, and it exists because of a
     * specific bug. Deciding *inside* the blocking call meant the decision was
     * made after the caller had already cancelled the coroutine `Job`; by then the
     * generation's own teardown had nulled [conversation] and cleared
     * [activeRequestId], so the cancel silently evaluated to "nothing to do" and
     * the native decode kept running against a handle the teardown had just freed.
     * Pinning the target here means a racing teardown cannot invalidate the
     * decision — and the caller can invoke the closure *before* it cancels the
     * `Job`, which is the ordering that actually stops the decode.
     *
     * @param requestId when non-null, cancel only if this is the request currently
     *   generating. Generations serialize on [lock], so cancelling a request that
     *   is still *queued* must not interrupt the unrelated one that is running —
     *   cancelling the queued request's `Job` is enough. Pass null for teardown
     *   paths that mean "stop whatever is running".
     *
     * When [requestId] is non-null it is captured *into* the closure and
     * re-checked against [activeRequestId] at execution time (see
     * [cancelCaptured]): the closure can be arbitrarily delayed on the cancel
     * executor, during which the target can finish naturally — leaving the
     * conversation alive — and a later, unrelated generation can start on it via
     * the append fast path. An isAlive check alone would let the stale closure
     * kill that later generation.
     *
     * Cancelling only the coroutine `Job` is never sufficient:
     * `nativeSendMessageAsync` runs on its own native thread, so a cancelled
     * collector leaves the decode running and the teardown that follows would
     * close a `Conversation`/`Engine` the native side is still using.
     * `Conversation.cancelProcess()` is the upstream-sanctioned interrupt
     * (Conversation.kt:405, v0.14.0); it surfaces to the collector as a
     * `CancellationException` because `JniMessageCallbackImpl.onError` maps native
     * status code 1 (`StatusCode::kCancelled`) to one.
     */
    fun captureNativeCancel(requestId: String? = null): (() -> Unit)? {
        if (requestId != null && activeRequestId != requestId) return null
        val captured = conversation ?: return null
        return { cancelCaptured(captured, requestId) }
    }

    /**
     * Blocking half of [captureNativeCancel].
     *
     * Safe to run even if [captured] was closed after it was captured, which is
     * the whole point of holding a reference rather than re-reading the field.
     * Upstream's `cancelProcess()` calls `checkIsAlive()` (a `check(isAlive)`) at
     * Conversation.kt:406 *before* it dereferences `handle` at :407, and `close()`
     * flips `_isAlive` via `compareAndSet` at :480 *before*
     * `nativeDeleteConversation` at :481. So a cancel on a closed conversation
     * raises `IllegalStateException` in Kotlin and never reaches JNI with a freed
     * handle. [nativeLifecycle] then closes the remaining gap: it stops `isAlive`
     * from flipping between that check and the JNI call.
     *
     * When [targetRequestId] is non-null, `cancelProcess()` additionally requires
     * `activeRequestId == targetRequestId` at execution time. The equality must be
     * *strict* — "target or null" would be wrong in both directions:
     *
     *  - Strict equality never misses a cancel that is needed. [generate] sets
     *    [activeRequestId] as the first statement inside [lock] and clears it only
     *    in its `finally`, still under the lock — so while the target's decode is
     *    live, [activeRequestId] still equals the target (by the time it is
     *    cleared, the flow has completed, the native cancel was already delivered
     *    by the same executor task that will cancel the `Job`, or the catch has
     *    closed the conversation and the isAlive check screens it).
     *  - Allowing null would reopen the stale-kill race in a narrower window:
     *    `activeRequestId == null` means [lock] may be free, so a new generation
     *    can acquire it and reach `sendMessageAsync` concurrently — [generate]
     *    never takes [nativeLifecycle], so nothing orders this closure's
     *    `cancelProcess()` against that decode's start. Reading `null` and then
     *    firing could land the cancel on the new generation. Strict equality has
     *    no such window: `activeRequestId == target` pins the target as the
     *    current [lock] holder, so no other generation's decode can be live or
     *    start before the JNI call lands (and if the target is already idle
     *    between decode-end and `finally`, `cancelProcess()` on an idle live
     *    conversation is documented upstream as a no-op, Conversation.kt:400).
     *
     * When [targetRequestId] is null (the teardown/all variant), cancelling
     * whatever is active on [captured] *is* the intent: every all-variant caller
     * (loadModel, unloadModel, onDestroy) goes on to destroy this conversation's
     * engine, so even a generation that started after capture is one the caller
     * means to end — it gets a clean terminal `error("cancelled")` via the
     * plugin's CancellationException arm. Generations on a *successor*
     * conversation (rebuild or reload) are protected by the captured reference
     * itself: the successor is a different object and [captured] is closed by
     * then, so the isAlive check screens the stale closure.
     */
    private fun cancelCaptured(captured: Conversation, targetRequestId: String?) {
        synchronized(nativeLifecycle) {
            if (!captured.isAlive) return
            if (targetRequestId != null && activeRequestId != targetRequestId) return
            runCatching { captured.cancelProcess() }
                .onFailure { Log.w(TAG, "cancelProcess() failed", it) }
        }
    }

    private fun unloadLocked() {
        discardConversationLocked()
        // Under [nativeLifecycle] for the same reason as the conversation close:
        // a concurrent cancelProcess() targets a conversation owned by this
        // engine, so deleting the engine must not overlap it.
        synchronized(nativeLifecycle) {
            engine?.let { existing ->
                if (existing.isInitialized()) {
                    runCatching { existing.close() }
                        .onFailure { Log.w(TAG, "Engine.close() failed", it) }
                }
            }
            engine = null
        }
        activeBackendValue = null
        modelPathValue = null
        supportsSpeculativeDecodingValue = null
    }

    private fun discardConversationLocked() {
        synchronized(nativeLifecycle) {
            conversation?.let { existing ->
                if (existing.isAlive) {
                    runCatching { existing.close() }
                        .onFailure { Log.w(TAG, "Conversation.close() failed", it) }
                }
            }
            conversation = null
        }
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
            try {
                runGeneration(request, emit)
            } catch (t: Throwable) {
                if (t !is CancellationException && isAppendPrefixMismatch(t)) {
                    // See isAppendPrefixMismatch's KDoc: our own signature check
                    // said the append fast path was safe, but LiteRT-LM's native
                    // side disagreed. Same remedy as a failed *our-side* prefix
                    // test — discard and replay — except here the caller must
                    // never see it: appendPlan finding this case impossible to
                    // predict is exactly why the retry lives here instead of in
                    // appendPlan itself.
                    Log.w(TAG, "native append-prefix check rejected the fast path; retrying via full rebuild", t)
                    discardConversationLocked()
                    runGeneration(request, emit, forceRebuild = true)
                } else {
                    throw t
                }
            }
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

    /**
     * Whether [t] is LiteRT-LM's own native append-safety check rejecting a
     * `sendMessageAsync` call — `LiteRtLmJniException("... Failed to start
     * nativeSendMessageAsync: INTERNAL: The new rendered template string does
     * not start with the previous rendered template string. old_string: ...
     * new_string: ...")` — rather than any other failure.
     *
     * **This is now a backstop, not the primary defense.** [IngestedEntry.EngineTurn]'s
     * `rawText` and `hadChannelContent` fields proactively refuse the fast path
     * whenever this host's own record of a turn's generated content (text
     * form, or channel presence) does not match what the caller reports back
     * — which covers both known triggers for this native rejection: a
     * stripped-template Qwen3 conversion inlining `<think>…</think>` as
     * literal answer text, and a jinja-preserving conversion (PiDroid's own
     * shipped `gbpeck/Qwen3-0.6B-litertlm-jinja` catalog entry among them)
     * routing the same kind of reasoning onto a separate "thought" channel
     * instead — either way `response-text-scanner.ts` / `event-adapter.ts`
     * never lets the caller replay it. Those checks are scoped to what this
     * host can see from its own message-key bookkeeping, though, so they
     * cannot be a complete substitute for the native layer's own re-render —
     * this catch exists for whatever divergence neither anticipates (a
     * different template quirk, a future upstream change, or simply a gap in
     * the reasoning above). Two independent layers for the same class of
     * native rejection is deliberate defense in depth: the first should make
     * this catch dead code for the cases reasoned through above, and the
     * second means a gap in the first still self-heals instead of failing the
     * turn visibly.
     *
     * A message-substring match rather than a distinct exception type because
     * `LiteRtLmJniException` (Conversation.kt's only documented JNI throw
     * type — see this file's header comment and [load]'s KDoc for the same
     * caveat re: MTP failures) carries no error code, so this is the only
     * signal available. Scoped as tightly as the observed error text allows to
     * avoid catching an unrelated native failure and masking it as a silent
     * rebuild-retry.
     */
    private fun isAppendPrefixMismatch(t: Throwable): Boolean =
        t.message?.contains(APPEND_PREFIX_MISMATCH_MARKER) == true

    /**
     * Rebuilds and resends [request] from scratch after [generate] caught
     * [isAppendPrefixMismatch] on the fast path. `forceRebuild = true` skips
     * straight to [rebuildPlan], matching what would have happened had
     * [appendPlan] itself judged the fast path unsafe — see that parameter's
     * use in this function.
     *
     * Safe to retry the *whole* request rather than resuming mid-stream:
     * "Failed to start nativeSendMessageAsync" (this exception's own wording)
     * means the native append-safety check runs before any token is decoded,
     * so no [HostEvent] has been emitted for this attempt yet when it throws.
     */
    private suspend fun runGeneration(
        request: HostRequest,
        emit: (HostEvent) -> Unit,
        forceRebuild: Boolean = false,
    ) {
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
            constrainedDecoding = constrainedDecodingFor(request, toolDescriptions),
            enableThinking = request.enableThinking,
        )

        val plan = if (forceRebuild) {
            rebuildPlan(activeEngine, request, toolDescriptions, wanted)
        } else {
            appendPlan(request.messages, wanted)
                ?: rebuildPlan(activeEngine, request, toolDescriptions, wanted)
        }

        val active = conversation
            ?: throw IllegalStateException("conversation missing after planning")

        val tokensBefore = runCatching { active.getTokenCount() }.getOrNull()
        var toolCallSeq = 0

        // Two upstream behaviours this loop depends on, neither statically
        // verifiable — both are Task 5 assertions:
        //
        //  1. Chunks are INCREMENTAL, not cumulative. Each chunk's text is
        //     forwarded as its own `text_delta`, so if the native layer ever sent
        //     the whole response so far per chunk, the caller would see the reply
        //     duplicated with growing prefixes rather than an error. Upstream's own
        //     TUI sample (`sendMessageAsync(readln()).collect { print(it) }` in
        //     docs/api/kotlin/getting_started.md and example/Main.kt) only reads
        //     correctly under incremental semantics.
        //  2. No chunk is dropped. `Conversation.sendMessageAsync`'s `callbackFlow`
        //     publishes with `trySend` and ignores the result
        //     (`val unused = trySend(message)`, Conversation.kt), into a buffer of
        //     the default 64. A decode that outruns this collector therefore drops
        //     deltas *silently* — no exception, just missing text.
        // Accumulates every Content.Text chunk this turn, verbatim, BEFORE any
        // app-side (JS) post-processing — see [IngestedEntry.EngineTurn.rawText]'s
        // KDoc for why the raw form (not what request-mapping.ts will later report
        // back) is what [appendPlan] needs to compare against.
        val rawTextBuilder = StringBuilder()
        // Whether ANY wire chunk this turn carried non-empty channel data (the
        // known case: THOUGHT_CHANNEL on a jinja-preserving artifact). See
        // [IngestedEntry.EngineTurn.hadChannelContent]'s KDoc for why this is a
        // second, independent trigger from the rawText check above rather than
        // something foldable into it: channel content is invisible to
        // rawTextBuilder entirely (it never touches Content.Text), so a turn
        // that used only the answer channel could still pass the rawText
        // comparison while carrying content this host cannot describe well
        // enough to compare. Checked against `.values` rather than just
        // [THOUGHT_CHANNEL] for the same "Content is a sealed hierarchy that
        // may grow" defensiveness as the Content.Text filter below — any
        // channel this host does not specifically know how to compare is
        // grounds to distrust the fast path past this turn, not just the one
        // channel key it happens to forward today.
        var hadChannelContent = false
        active.sendMessageAsync(plan.outgoing, extraContext(request)).collect { chunk ->
            if (chunk.channels.values.any { it.isNotEmpty() }) {
                hadChannelContent = true
            }
            // Thinking (jinja-preserving artifacts) rides on the "thought"
            // channel, NOT in contents — forward its delta first so it precedes
            // this chunk's answer text, matching the order the model produced
            // them (thinking, then answer). Each chunk's channel value is the
            // NEW fragment, not the whole thought so far — the same incremental
            // streaming as `contents` text below (confirmed against a real
            // LiteRT-LM stream), so it is forwarded as-is with no accumulation.
            // Stripped-template artifacts leave this null and inline `<think>`
            // in the text instead — which is exactly the content rawTextBuilder
            // below must capture, since that inline form is what makes the
            // caller's later replay diverge from the engine's real output.
            chunk.channels[THOUGHT_CHANNEL]?.takeIf { it.isNotEmpty() }?.let {
                emit(HostEvent.ThinkingDelta(it))
            }
            // Upstream's jsonToMessage keeps only Content.Text entries, so this
            // filter is exhaustive in practice; written defensively anyway
            // because Content is a sealed hierarchy that may grow.
            for (content in chunk.contents.contents) {
                if (content is Content.Text && content.text.isNotEmpty()) {
                    rawTextBuilder.append(content.text)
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
        // caller will send back as assistant message(s) next turn — hence the
        // trailing marker, bounded by how many wire messages that answer can
        // legitimately become: one per tool call, or one for a text-only turn.
        // Over-counting here would reintroduce the unbounded-skip bug the bound
        // exists to prevent, so this must never be padded "just in case".
        ingested = plan.ingestedAfterSend +
            IngestedEntry.EngineTurn(maxOf(1, toolCallSeq), rawTextBuilder.toString(), hadChannelContent)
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
     * *own* replies cannot be matched the same way up front — the caller
     * re-serializes them into the next request's history and there is no
     * static guarantee of a byte-identical round-trip (whitespace, how many
     * wire messages one multi-tool-call turn becomes, or app-side
     * post-processing that strips reasoning content out of what gets replayed
     * — see [EngineTurn.rawText] and [EngineTurn.hadChannelContent]). So those
     * positions are matched by role first ([EngineTurn]), then verified by
     * content once this host's own record of what it actually generated is
     * available. Anything that does not line up simply fails the prefix test
     * and falls back to a full replay, which is correct.
     */
    private sealed class IngestedEntry {
        data class Exact(val key: String) : IngestedEntry()

        /**
         * A turn the engine produced, spanning at most [maxAssistantMessages]
         * consecutive assistant messages on the wire, whose first message's
         * text the engine actually generated verbatim as [rawText] — unless
         * [hadChannelContent], in which case the fast path is refused past
         * this turn unconditionally, [rawText] match or not.
         *
         * **[maxAssistantMessages] bound.** Load-bearing, not an optimization.
         * Role-only matching with no cap would let *any* run of assistant
         * messages at this position be skipped — including one the caller
         * inserted that the engine never saw (`[U1, A_engine, A_injected,
         * U2]` would send only `U2` and the model would never be shown
         * `A_injected`). That is precisely the silently-wrong context that
         * content hashing exists to prevent, so consumption is capped at what
         * the engine actually emitted: one message per tool call, or one for
         * a text-only turn. Anything beyond the cap stays in the delta, which
         * then fails to be expressible as a single send and forces a replay.
         *
         * **Why two separate signals, not one.** A real field report —
         * `nativeSendMessageAsync` throwing `INTERNAL: The new rendered
         * template string does not start with the previous rendered template
         * string` on the append immediately following a turn whose answer
         * opened with thinking — turned out to have two independent causes
         * depending on how the loaded `.litertlm` artifact packages
         * reasoning (see "Thinking surfaces two ways" in
         * docs/architecture/local-llm.md), and PiDroid ships **both** kinds in
         * its catalog:
         *  - A **stripped-template** conversion (`litert-community`'s
         *    defaults) has the model emit `<think>…</think>` as literal
         *    inline `Content.Text` — real reasoning, or on a trivial prompt an
         *    empty stub the model produces on its own initiative, regardless
         *    of the `enable_thinking` request field (a stripped template never
         *    reads that variable at all). [rawText] below catches this: it is
         *    literally present in, and then absent from, the same text field
         *    being compared.
         *  - A **jinja-preserving** conversion — including
         *    `gbpeck/Qwen3-0.6B-litertlm-jinja`, PiDroid's own actually-shipped
         *    Qwen3 0.6B catalog entry (`src/local-llm/catalog.ts`), built
         *    specifically so `enable_thinking` and tool-calling work — routes
         *    the same kind of reasoning onto LiteRT-LM's separate "thought"
         *    channel (`Message.channels["thought"]`) instead of `Content.Text`.
         *    [rawText] alone is blind to this: the content never touches
         *    `Content.Text`, so a channel-only turn would pass a [rawText]
         *    comparison even though LiteRT-LM's real KV-cache render for the
         *    turn still contains it. [hadChannelContent] is the independent
         *    trigger for this case — see its own KDoc.
         *
         * **[rawText] check.** [runGeneration] records every `Content.Text`
         * chunk it streamed for this turn, concatenated, BEFORE any app-side
         * (JS) post-processing runs on it. [appendPlan] compares this against
         * the caller's own reported text for the position's first message
         * (where `request-mapping.ts`'s `mapAssistantMessage` attaches any
         * text) and refuses the fast path past this turn on a mismatch —
         * `response-text-scanner.ts` splits inline thinking out of that field
         * before `mapAssistantMessage` ever sees it (mapping decision 5: a
         * `ThinkingContent` block is dropped, no marker), so the very next
         * turn's reported text for this position is shorter than what the
         * engine's own KV cache actually holds for it.
         *
         * Either signal firing is knowable the moment [runGeneration] finishes
         * streaming the turn, so refusing the fast path here, proactively, is
         * strictly better than discovering it only when LiteRT-LM's own native
         * append-safety re-render rejects the send (see
         * [isAppendPrefixMismatch], which remains as a backstop for whatever
         * neither signal anticipates — e.g. a future channel this host does
         * not yet forward, or an artifact family neither of the two above) —
         * it costs the same one extra rebuild, without first paying for a
         * doomed native call and a caught exception.
         */
        data class EngineTurn(
            val maxAssistantMessages: Int,
            val rawText: String,
            /**
             * Whether ANY wire chunk of this turn carried non-empty
             * [com.google.ai.edge.litertlm.Message.channels] data — checked
             * against every channel key present, not just [THOUGHT_CHANNEL],
             * the same "Content is a sealed hierarchy that may grow"
             * defensiveness [runGeneration]'s `Content.Text` filter already
             * uses. See this class's "Why two separate signals" section: this
             * is the trigger for a jinja-preserving artifact's reasoning,
             * which [rawText] cannot see at all because it never touches
             * `Content.Text`. True unconditionally forces a rebuild for the
             * very next append attempting to extend past this position — there
             * is no text to compare here, only presence, since this host does
             * not know (and per the model-agnostic design in
             * docs/architecture/local-llm.md's "Why app-side and not in
             * LiteRtLmEngineHost.kt", should not need to know) the exact
             * template wrapper LiteRT-LM's own render would apply around it.
             */
            val hadChannelContent: Boolean,
        ) : IngestedEntry()
    }

    private data class ConversationSignature(
        val systemPrompt: String?,
        val toolDescriptions: List<String>,
        val temperature: Double?,
        /** Baked into the conversation at creation time, so a change must rebuild. */
        val constrainedDecoding: Boolean,
        /**
         * Part of the signature because it changes how the *preface and the
         * already-ingested history* were rendered, not just the next message:
         * flipping it has to tear the conversation down and replay, exactly
         * like a changed system prompt or tool set.
         */
        val enableThinking: Boolean?,
    )

    /**
     * Fast path: reuse the live conversation and send only what is new.
     *
     * Walks the ingested prefix against [messages] with two cursors rather than
     * one shared index, because the two are not necessarily the same length: an
     * [IngestedEntry.EngineTurn] can consume several consecutive assistant
     * messages, since one engine turn comes back re-serialized as one wire message
     * per tool call — the flat `LlmMessage` shape carries at most one. Matching
     * them one-for-one would push every parallel-tool-call turn onto the slow path
     * for no reason. Consumption is capped at
     * [IngestedEntry.EngineTurn.maxAssistantMessages]; see that KDoc for why the
     * cap is a correctness requirement rather than a tuning knob. Each
     * [IngestedEntry.EngineTurn] range is additionally verified against
     * [IngestedEntry.EngineTurn.hadChannelContent] (unconditional) and
     * [IngestedEntry.EngineTurn.rawText] (content match) — see those fields'
     * KDocs for why a caller-reported turn can extend the prefix by role while
     * still not being safe to append past.
     *
     * Returns null — meaning "rebuild" — if there is no live conversation, if it
     * was built from a different config, if [messages] is not an extension of the
     * ingested prefix, if it adds nothing new, if an engine turn carried channel
     * content or its reported text does not match what was actually generated,
     * or if the delta is not expressible as a single send.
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
                    val rangeStart = cursor
                    var consumed = 0
                    while (
                        consumed < entry.maxAssistantMessages &&
                        cursor < messages.size &&
                        messages[cursor].role == ROLE_ASSISTANT
                    ) {
                        cursor++
                        consumed++
                    }
                    // See EngineTurn.hadChannelContent's KDoc: a jinja-preserving
                    // artifact's reasoning rides a channel rawText never saw, so
                    // this gate is unconditional — no text to compare, only
                    // presence.
                    if (entry.hadChannelContent) return null
                    // See EngineTurn.rawText's KDoc: the caller's own report of
                    // what this turn said must match what the engine actually
                    // generated for it, or the KV cache holds content (typically
                    // stripped inline thinking) the caller can no longer
                    // describe — trust nothing past this position.
                    if (messages[rangeStart].text.orEmpty() != entry.rawText) return null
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
     * Side effects: replaces [conversation] and [signature], and clears [ingested]
     * (via `discardConversationLocked`). It deliberately does *not* pre-populate
     * [ingested] with the replayed prefix — that is committed by [runGeneration]
     * only once the flow completes, so any failure in between leaves a fresh
     * conversation described by an empty prefix, which `generate`'s outer catch
     * then discards outright. Both states are consistent; neither can be read as a
     * prefix the conversation does not hold.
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

    /**
     * Whether a LiteRT vendor dispatch library is present in the app's
     * [nativeLibraryDir] — the directory [engineConfig] points `Backend.NPU` at.
     *
     * LiteRT does not `dlopen` the dispatch library by soname; it resolves it by
     * a filesystem walk of that directory (`FindLiteRtDispatchSharedLibs` →
     * `std::filesystem::directory_iterator`), `dlopen`ing whichever
     * `libLiteRtDispatch*.so` it finds — the vendor is chosen by which file is
     * present, not by name. So the check mirrors that: any `libLiteRtDispatch*.so`
     * regular file in the directory means the NPU backend is at least attemptable.
     * `scripts/fetch-npu-runtime.sh` places `libLiteRtDispatch_GoogleTensor.so`
     * there at build time, and `useLegacyPackaging = true` is what extracts it
     * out of the APK into this directory at install time (see the app module's
     * `build.gradle.kts` and
     * docs/superpowers/specs/2026-08-03-tensor-npu-runtime-bundling-design.md).
     */
    /**
     * Raise LiteRT / LiteRT-LM's own **native** log severity to VERBOSE, once
     * per process, on debuggable builds only.
     *
     * The native layer has its own severity filter, independent of Android's
     * log-tag levels — `adb shell setprop log.tag.litert VERBOSE` does not
     * reach it. Without this, the lines that explain *why* an NPU load failed
     * are simply never emitted, and all we see is the one-line warning
     * `[npu_registry.cc:34] NPU accelerator could not be loaded and
     * registered: kLiteRtStatusErrorInvalidArgument` followed by a native
     * `abort()` inside `nativeCreateEngine` — which is exactly where the
     * Pixel 10 Pro investigation stalled.
     *
     * What this unlocks, all logged under tag `litert` / `native`:
     *  - `Dispatch API is (not) statically linked.` — decides whether LiteRT
     *    even checks for a dispatch library directory.
     *  - `Setting dispatch library path from main_executor_settings: <dir>` vs.
     *    `No valid library path provided.` — whether the `nativeLibraryDir` we
     *    pass via [Backend.NPU] actually reached the LiteRT environment as
     *    `kLiteRtEnvOptionTagDispatchLibraryDir`.
     *
     * Those three lines discriminate between the only two branches that can
     * produce `kLiteRtStatusErrorInvalidArgument` out of
     * `LiteRtRegisterNpuAccelerator` (null environment handle, or the dispatch
     * library directory option being unset).
     *
     * Debuggable-only, and deliberately not a wire field: it is a diagnostic,
     * it is global process state (`Engine.setNativeMinLogSeverity` affects
     * every engine instance), and release builds should not pay for verbose
     * native logging. `ApplicationInfo.FLAG_DEBUGGABLE` is used rather than
     * `BuildConfig.DEBUG` because this is a library module — its own
     * `BuildConfig` describes the plugin, not the consuming app.
     */
    private fun raiseNativeLogSeverityOnDebugBuilds() {
        if (nativeLogSeverityRaised) return
        nativeLogSeverityRaised = true
        val debuggable = (appContext.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
        if (!debuggable) return
        runCatching { Engine.setNativeMinLogSeverity(LogSeverity.VERBOSE) }
            .onSuccess { Log.i(TAG, "native LiteRT log severity raised to VERBOSE (debuggable build)") }
            .onFailure { Log.w(TAG, "could not raise native LiteRT log severity", it) }
    }

    private fun npuDispatchLibraryPresent(): Boolean {
        val dir = File(appContext.applicationInfo.nativeLibraryDir)
        val libs = dir.listFiles { f -> f.isFile && f.name.startsWith("libLiteRtDispatch") }
        return libs != null && libs.isNotEmpty()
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
        ExperimentalFlags.enableConversationConstrainedDecoding =
            constrainedDecodingFor(request, toolDescriptions)

        return ConversationConfig(
            extraContext = extraContext(request),
            systemInstruction = request.systemPrompt
                ?.takeIf { it.isNotEmpty() }
                ?.let { Contents.of(it) },
            initialMessages = historyMessages(history),
            tools = toolDescriptions.map { tool(openApiTool(it)) },
            samplerConfig = samplerConfig(request.temperature),
            // pi-ai executes tools; LiteRT-LM must hand the calls back instead
            // of running them (its OpenApiTool.execute is never invoked when
            // this is false — see Conversation.JniMessageCallbackImpl.onMessage).
            automaticToolCalling = false,
        )
    }

    /**
     * Resolves [HostRequest.constrainedDecoding] against the request's tool set.
     *
     * `"on"`/`"off"` force the flag; anything else — including null and an
     * unrecognized string — falls back to the heuristic this host used before
     * the knob existed (on iff tools are declared). Deliberately lenient rather
     * than throwing: an unknown mode should degrade to the established default,
     * not fail a generation.
     */
    private fun constrainedDecodingFor(request: HostRequest, toolDescriptions: List<String>): Boolean =
        when (request.constrainedDecoding?.lowercase()) {
            CONSTRAINED_DECODING_ON -> true
            CONSTRAINED_DECODING_OFF -> false
            else -> toolDescriptions.isNotEmpty()
        }

    /**
     * Variables handed to LiteRT-LM's prompt-template renderer.
     *
     * Passed in BOTH places that render a template, because they render
     * different parts of the prompt and neither inherits from the other:
     * [ConversationConfig.extraContext] covers the preface and the
     * `initialMessages` replay, while the `extraContext` argument to
     * `sendMessageAsync` covers the message being sent — which is the one that
     * carries the generation prompt, and therefore the one that decides whether
     * an empty `<think></think>` block is pre-filled for this turn. Passing
     * only the config's would leave every appended (fast-path) turn rendering
     * with the template default.
     *
     * Empty when the caller said nothing, which is not the same as `false`:
     * an absent variable lets the template's own `default(...)` apply.
     * Templates that never reference `enable_thinking` ignore it — an unused
     * variable in a Jinja render, not an error — so this needs no per-model
     * branching here; the catalog decides who gets a value.
     */
    private fun extraContext(request: HostRequest): Map<String, Any> =
        request.enableThinking?.let { mapOf(EXTRA_CONTEXT_ENABLE_THINKING to it) }.orEmpty()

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

    /**
     * Replays a history as `ConversationConfig.initialMessages`.
     *
     * Runs of consecutive `toolResult` messages are folded into a single
     * `Message.tool` with one `Content.ToolResponse` per result, because that is
     * exactly what the append path sends for the same messages
     * ([outgoingMessage]). Mapping them 1:1 instead would make a rebuilt
     * conversation render a *different* prompt from an appended one for the same
     * history — and since the whole point of the rebuild path is to reproduce the
     * fast path's context, that divergence would show up as "the model behaves
     * differently after a replay", which is close to unfalsifiable in a test.
     */
    private fun historyMessages(history: List<HostMessage>): List<Message> {
        val out = mutableListOf<Message>()
        var i = 0
        while (i < history.size) {
            if (history[i].role == ROLE_TOOL_RESULT) {
                val run = mutableListOf<Content>()
                while (i < history.size && history[i].role == ROLE_TOOL_RESULT) {
                    run.add(toolResponse(history[i]))
                    i++
                }
                out.add(Message.tool(Contents.of(run)))
            } else {
                out.add(historyMessage(history[i]))
                i++
            }
        }
        return out
    }

    /** A single non-`toolResult` history entry. See [historyMessages]. */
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
                // Both clamped: the wire type is u32 on the Rust side, so a
                // negative would fail deserialization and kill the stream over
                // what is only a telemetry event.
                promptTokens = before.coerceAtLeast(0),
                completionTokens = (after - before).coerceAtLeast(0),
            )
        )
    }

    private fun describe(t: Throwable): String =
        t.message?.takeIf { it.isNotBlank() } ?: t.javaClass.name

    companion object {
        private const val TAG = "LocalLlm"

        /**
         * Guards [raiseNativeLogSeverityOnDebugBuilds] to one call per process.
         *
         * Companion-scoped, not instance-scoped, because
         * `Engine.setNativeMinLogSeverity` is global native state — a second
         * host instance setting it again would be harmless but would repeat the
         * log line. `@Volatile` rather than a lock: the only cost of a lost
         * race is setting the same value twice.
         */
        @Volatile
        private var nativeLogSeverityRaised = false

        const val ROLE_USER = "user"
        const val ROLE_ASSISTANT = "assistant"
        const val ROLE_TOOL_RESULT = "toolResult"

        /** Prompt-template variable name; see [LiteRtLmEngineHost.extraContext]. */
        private const val EXTRA_CONTEXT_ENABLE_THINKING = "enable_thinking"

        /** See [LiteRtLmEngineHost.isAppendPrefixMismatch]. */
        private const val APPEND_PREFIX_MISMATCH_MARKER =
            "does not start with the previous rendered template string"

        /**
         * [Message.channels] key that a jinja-preserving `.litertlm` conversion
         * assigns to the thinking block. The conversion's packaging step names
         * it "thought" (litert_torch's `channel.channel_name = 'thought'` when
         * the template contains `<think>`); we forward its content as
         * [HostEvent.ThinkingDelta]. Absent on stripped-template artifacts,
         * which inline `<think>…</think>` as answer text instead.
         */
        private const val THOUGHT_CHANNEL = "thought"

        private const val BACKEND_NPU = "npu"
        private const val BACKEND_GPU = "gpu"
        private const val BACKEND_CPU = "cpu"

        private const val CONSTRAINED_DECODING_ON = "on"
        private const val CONSTRAINED_DECODING_OFF = "off"

        private const val SPEC_DECODING_AUTO = "auto"
        private const val SPEC_DECODING_ON = "on"
        private const val SPEC_DECODING_OFF = "off"

        /**
         * Field separator for [messageKey].
         *
         * U+0001 cannot appear *unescaped* in a JSON string, but it can
         * certainly appear in one as a "backslash-u-0001" escape (spelled out
         * rather than written literally: Kotlin does not process unicode
         * escapes inside comments, but Java's lexer does, and this file's
         * conventions should not depend on that difference) -- and by the time
         * [messageKey] runs these fields are already-deserialized Kotlin
         * Strings, so message content genuinely CAN contain this character.
         * The separator is therefore only a cheap guard against *accidental*
         * field-boundary aliasing (a `text` that happens to end exactly where
         * the next field begins), not something content is unable to produce.
         *
         * What the comparison actually rests on is that [messageKey] does not
         * compare the separated body at all: it folds it into
         * `role:length:hashCode`. The length pins total content size and the
         * hash pins its arrangement, so two genuinely different messages
         * colliding takes a 32-bit String.hashCode collision at an identical
         * length. That is a change-detection fingerprint, not a cryptographic
         * commitment -- proportionate here because both sides of the
         * comparison are conversation history this app's own worker produced,
         * and the failure mode of a collision is a wrong prefix-delta
         * decision, which [rebuildPlan] already exists to absorb.
         */
        private const val SEP = '\u0001'

        // Only used when the request specifies a temperature — see samplerConfig.
        private const val DEFAULT_TOP_K = 40
        private const val DEFAULT_TOP_P = 0.95
    }
}
