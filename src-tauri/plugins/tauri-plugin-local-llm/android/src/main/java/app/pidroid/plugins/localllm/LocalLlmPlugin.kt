// tauri-plugin-local-llm — Android implementation.
//
// Deliberately self-contained: no PiDroid-specific imports or references.
// Everything this plugin needs comes from the Android SDK, kotlinx.coroutines,
// the LiteRT-LM Kotlin API (via LiteRtLmEngineHost) and the Tauri Android core
// (`app.tauri.*`, provided by the `:tauri-android` Gradle project every Tauri
// Android app/plugin depends on).
//
// This class is only the adapter: it parses `Invoke` args into the Tauri-free
// shapes LiteRtLmEngineHost speaks, moves the work off the IPC thread, owns the
// per-request `Job` registry, and serializes `HostEvent`s onto the `onEvent`
// channel in the wire shape frozen in src/models.rs. All engine and
// conversation-state logic lives in LiteRtLmEngineHost.kt.
package app.pidroid.plugins.localllm

import android.app.Activity
import android.content.Context
import android.util.Log
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.json.JSONObject

// ---------------------------------------------------------------------------
// Invoke args.
//
// Field names must stay camelCase exactly as written — they are deserialized
// as-is by Jackson (the Tauri Android core's ObjectMapper applies no
// naming-strategy override) from the payloads `src/mobile.rs` serializes with
// `#[serde(rename_all = "camelCase")]`. Unknown properties are ignored
// (PluginManager disables FAIL_ON_UNKNOWN_PROPERTIES), missing ones are not:
// nested types therefore use plain defaults rather than `lateinit`, so a
// malformed history entry degrades to an empty field instead of throwing
// UninitializedPropertyAccessException from inside a coroutine.
// ---------------------------------------------------------------------------

@InvokeArg
class LoadModelArgs {
    lateinit var modelPath: String
    lateinit var backend: String
    var cacheDir: String? = null

    /** "auto" | "on" | "off". Missing/null means "auto" — see LiteRtLmEngineHost.load's KDoc. */
    var speculativeDecoding: String? = null
}

@InvokeArg
class LlmMessageArg {
    var role: String = ""
    var text: String? = null
    var toolCallId: String? = null
    var toolName: String? = null
    var argsJson: String? = null
    var resultJson: String? = null
}

@InvokeArg
class LlmToolDeclArg {
    var name: String = ""
    var description: String = ""
    var parametersJsonSchema: String = ""
}

@InvokeArg
class GenerateArgs {
    lateinit var requestId: String
    var messages: List<LlmMessageArg> = emptyList()
    var systemPrompt: String? = null
    var tools: List<LlmToolDeclArg>? = null
    var maxTokens: Int? = null
    var temperature: Double? = null

    /** See [HostRequest.enableThinking]. Null leaves the template default alone. */
    var enableThinking: Boolean? = null

    /** "auto" | "on" | "off"; null means "auto". See [HostRequest.constrainedDecoding]. */
    var constrainedDecoding: String? = null

    /**
     * The event stream. A `Channel` declared as an `@InvokeArg` field is how the
     * Tauri Android core hands over a `tauri::ipc::Channel` — `ChannelDeserializer`
     * turns the `__CHANNEL__:<id>` string `mobile.rs` sends into this object.
     */
    lateinit var onEvent: Channel
}

@InvokeArg
class CancelGenerationArgs {
    lateinit var requestId: String
}

@TauriPlugin
class LocalLlmPlugin(activity: Activity) : Plugin(activity) {

    // applicationContext only — never the Activity. The engine outlives any
    // single Activity instance, and LiteRtLmEngineHost only needs the context to
    // resolve applicationInfo.nativeLibraryDir for the NPU backend.
    private val appContext: Context = activity.applicationContext

    private val host = LiteRtLmEngineHost(appContext)

    // Dispatchers.Default: everything dispatched here is CPU-bound native work
    // (model load, prefill, decode), not I/O waiting. SupervisorJob so one
    // failed generation cannot cancel a sibling or poison the scope.
    private val scope = CoroutineScope(Dispatchers.Default + SupervisorJob())

    /**
     * Separate, never-cancelled scope used only by [onDestroy], which has to
     * release the native engine *after* cancelling [scope] and so cannot use it.
     */
    private val teardownScope = CoroutineScope(Dispatchers.Default + SupervisorJob())

    private val jobs = ConcurrentHashMap<String, Job>()

    /**
     * Where native-cancel requests run.
     *
     * `@Command` bodies execute on the Android **main/UI thread** — wry registers
     * its MainPipe callback on `ThreadLooper::for_thread()` from the Activity's
     * thread, and `PluginManager.dispatchPluginMessage` then calls
     * `plugin.invoke(invoke)` synchronously with no thread hop. So a `@Command`
     * that invoked `LiteRtLmEngineHost.captureNativeCancel`'s closure directly would
     * wait on the host's `nativeLifecycle` monitor *on the UI thread*, and a
     * teardown holding that monitor across
     * `nativeDeleteConversation`/`nativeDeleteEngine` (a multi-hundred-MB free,
     * duration unmeasured) turns "stop" into an ANR — the exact opposite of what
     * the lock-free cancel design is for.
     *
     * Single-threaded so concurrent cancels serialize here instead of piling up
     * threads against the monitor, and daemon so a stuck native destructor can
     * never keep the process alive. Ordering is still enforced by the monitor;
     * this only decides *who waits*. Submission is non-blocking, so in the common
     * case (monitor free) the native cancel is delivered essentially immediately.
     *
     * Tasks submitted here also carry the *Kotlin* cancellation that must follow
     * the native cancel (`Job.cancel()`, and in [onDestroy] `scope.cancel()`), so
     * that the two happen in a guaranteed order — see [stopAllGenerations].
     */
    private val nativeCancelExecutor = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "local-llm-cancel").apply { isDaemon = true }
    }

    // -----------------------------------------------------------------------
    // Commands
    // -----------------------------------------------------------------------

    /**
     * Resolves only once the engine is up, because the caller needs the
     * `activeBackend` that actually initialized. Upstream documents
     * `Engine.initialize()` at up to ~10 s, hence the dispatch off the IPC
     * thread.
     *
     * In-flight generations are cancelled first, for the same reason
     * [unloadModel] does it — and here it is a correctness requirement rather
     * than just responsiveness. `LiteRtLmEngineHost.load` unloads the previous engine
     * before its first attempt, so leaving a generation running would leave it
     * decoding against an engine that is about to be closed; and since `load`
     * queues on the same mutex the generation holds, the JS promise would
     * otherwise hang for the whole remaining decode with no timeout.
     *
     * Callers should note that a rejected `loadModel` leaves *no* model loaded,
     * not the previous one — see `LiteRtLmEngineHost.load`'s "not atomic" note.
     */
    @Command
    fun loadModel(invoke: Invoke) {
        val args = invoke.parseArgs(LoadModelArgs::class.java)
        stopAllGenerations()
        launchSettling(invoke) {
            try {
                val result = host.load(args.modelPath, args.backend, args.cacheDir, args.speculativeDecoding)
                val response = JSObject().put("activeBackend", result.activeBackend)
                // Omitted rather than null when absent, matching LoadModelResponse's
                // `skip_serializing_if = "Option::is_none"` on the Rust side.
                result.supportsSpeculativeDecoding?.let { response.put("supportsSpeculativeDecoding", it) }
                invoke.resolve(response)
            } catch (cancelled: CancellationException) {
                invoke.reject("loadModel cancelled")
                throw cancelled
            } catch (t: Throwable) {
                invoke.reject(describe(t))
            }
        }
    }

    /**
     * Resolves immediately: `generate`'s result is the event stream, not a
     * return value (its Rust counterpart returns `Result<()>`). Everything the
     * caller cares about — including failures once the coroutine is running —
     * arrives on `onEvent` as a terminal `done`/`error` event.
     */
    @Command
    fun generate(invoke: Invoke) {
        val args = invoke.parseArgs(GenerateArgs::class.java)
        val channel = args.onEvent
        val request = args.toHostRequest()

        val started = AtomicBoolean(false)
        val job = scope.launch {
            started.set(true)
            try {
                host.generate(request) { event -> channel.send(event.toJSObject()) }
            } catch (cancelled: CancellationException) {
                // Terminal event for the cancelled stream. Emitted here rather
                // than in the host so it also covers cancellation that happens
                // before the host's body ever runs (e.g. while it is still
                // waiting for the engine lock). `Channel.send` is not a
                // suspending call, so it works fine from a cancelled coroutine —
                // but it does cross JNI, so it gets the same runCatching as the
                // Throwable arm below: a throw here would escape into
                // scope.launch, which has no CoroutineExceptionHandler.
                runCatching { channel.send(errorEvent("cancelled")) }
                    .onFailure { Log.w(TAG, "could not deliver cancelled event", it) }
            } catch (t: Throwable) {
                // The host already terminates the stream for its own failures —
                // but it does so by calling `emit`, which crosses JNI via
                // `Channel.send`. If *that* throws, the exception escapes into
                // `scope.launch`, which has no CoroutineExceptionHandler, so
                // Android's default handler takes the whole process down and the
                // caller never gets a terminal event. Nothing below is allowed to
                // throw further, hence the runCatching.
                Log.e(TAG, "generate failed outside the host's error path", t)
                runCatching { channel.send(errorEvent(describe(t))) }
                    .onFailure { Log.e(TAG, "could not deliver terminal error event", it) }
            }
        }

        // Atomic swap rather than remove-then-put: two concurrent generate calls
        // sharing a requestId would otherwise be able to interleave and leave the
        // losing job unregistered (so uncancellable) while both write one channel.
        //
        // Unique requestIds per generate call are the CALLER's contract. This
        // swap is only a last-resort defence: it cancels the displaced Job
        // without a preceding native cancel (the round-3 ordering cannot be
        // provided here — with a reused id, LiteRtLmEngineHost's id-keyed cancel
        // guard cannot distinguish the displaced generation from this new one,
        // so a targeted native cancel could kill the wrong request). A caller
        // that reuses a live requestId therefore risks its displaced decode
        // running on natively until it completes or the conversation is torn
        // down; do not "fix" this here — fix the caller.
        jobs.put(request.requestId, job)?.cancel()
        job.invokeOnCompletion {
            jobs.remove(request.requestId, job)
            // Same exact-rather-than-racy shutdown guard as `launchSettling`, but
            // this command's failure channel is the event stream, not the invoke:
            // if the body provably never ran, nothing has terminated the stream,
            // so the caller would wait forever.
            if (!started.get()) {
                runCatching { channel.send(errorEvent("plugin has been destroyed")) }
            }
        }

        invoke.resolve()
    }

    /**
     * Fire-and-forget: resolves as soon as the cancel has been *requested*, not
     * once the generation has stopped. The generation's own terminal `error`
     * event on `onEvent` is what tells the caller it actually ended.
     */
    @Command
    fun cancelGeneration(invoke: Invoke) {
        val args = invoke.parseArgs(CancelGenerationArgs::class.java)
        val requestId = args.requestId

        // Phase 1, here on the UI thread: decide *what* to stop. Both reads are
        // cheap and lock-free. Capturing now is what stops the racing teardown
        // from invalidating the decision — see LiteRtLmEngineHost.captureNativeCancel.
        val nativeCancel = host.captureNativeCancel(requestId)
        val job = jobs[requestId]

        // Phase 2, off-thread: stop it, native side first. Both steps live in the
        // SAME task because only that gives ordering in *execution* order —
        // submitting the native cancel and then cancelling the Job inline here
        // would let the Job's teardown free the conversation before the queued
        // native cancel ever ran.
        submitNativeCancel {
            nativeCancel?.invoke()
            if (job != null) {
                // Two-arg remove so a newer generation that reused this
                // requestId keeps its registration; cancelling the job we
                // captured is still correct either way.
                jobs.remove(requestId, job)
                job.cancel()
            }
        }
        invoke.resolve()
    }

    @Command
    fun unloadModel(invoke: Invoke) {
        // Cancel first, then unload: `host.unload()` waits on the same lock a
        // running generation holds, so without this it would block until the
        // generation finished on its own.
        stopAllGenerations()
        launchSettling(invoke) {
            try {
                host.unload()
                invoke.resolve()
            } catch (cancelled: CancellationException) {
                invoke.reject("unloadModel cancelled")
                throw cancelled
            } catch (t: Throwable) {
                invoke.reject(describe(t))
            }
        }
    }

    /**
     * Answered on the calling thread. [LiteRtLmEngineHost.status] is deliberately
     * lock-free so this stays truthful and instant even mid-generation, which is
     * what lets callers poll it unconditionally.
     */
    @Command
    fun status(invoke: Invoke) {
        val snapshot = host.status()
        val result = JSObject().put("loaded", snapshot.loaded)
        // Omitted rather than null when absent, matching StatusResponse's
        // `skip_serializing_if = "Option::is_none"` on the Rust side.
        snapshot.modelPath?.let { result.put("modelPath", it) }
        snapshot.activeBackend?.let { result.put("activeBackend", it) }
        snapshot.supportsSpeculativeDecoding?.let { result.put("supportsSpeculativeDecoding", it) }
        invoke.resolve(result)
    }

    /**
     * Reports the device's SoC identifiers for per-SoC model selection.
     * `SOC_MANUFACTURER`/`SOC_MODEL` were only added in API 31 (Android 12);
     * below that they resolve as explicit JSON `null` rather than being
     * omitted, matching the guest-js `string | null` (not optional) typing.
     * `HARDWARE`/`BOARD` have existed since API 1, so they're always reported.
     */
    @Command
    fun getDeviceSoc(invoke: Invoke) {
        val obj = JSObject()
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) {
            obj.put("socManufacturer", android.os.Build.SOC_MANUFACTURER)
            obj.put("socModel", android.os.Build.SOC_MODEL)
        } else {
            obj.put("socManufacturer", JSONObject.NULL)
            obj.put("socModel", JSONObject.NULL)
        }
        obj.put("hardware", android.os.Build.HARDWARE)
        obj.put("board", android.os.Build.BOARD)
        invoke.resolve(obj)
    }

    /**
     * Tauri's Android core calls this on the outgoing `Plugin` instance when the
     * hosting `Activity` is destroyed (a configuration change such as rotation
     * recreates the `Activity`, which recreates every `@TauriPlugin` with it —
     * see `Plugin.kt`'s `triggerOnDestroy`, which calls this overload before the
     * deprecated no-arg one). Without this override, `scope` (backed by a
     * `SupervisorJob`, so cancelling one generation can't cancel it) is never
     * cancelled and every in-flight generation keeps decoding forever on an
     * orphaned plugin instance.
     *
     * The engine is released too, not just the coroutines: a LiteRT-LM engine
     * pins the whole model in native memory (hundreds of MB), so leaking one per
     * Activity recreation is an OOM, not a slow drip. The cost is that the model
     * must be reloaded (~10 s) after a configuration change; keeping it warm
     * across recreations would mean hoisting the engine into process-scoped
     * state, which is a larger design change than this plugin should make on its
     * own.
     */
    override fun onDestroy(activity: AppCompatActivity) {
        // Runs on the UI thread, so nothing here may block.
        //
        // `scope.cancel()` and the unload are inside the `then` block, not called
        // here, for the same reason `Job.cancel()` is: they take effect inline,
        // so calling them here would cancel the generations — and let their
        // teardown free the conversation — before the queued native cancel had a
        // chance to run. That is exactly the inversion this round fixes; the
        // teardown path had it too.
        val submitted = stopAllGenerations {
            scope.cancel()
            // teardownScope, not `scope`: `scope` has just been cancelled. Ordering
            // works out on its own from here — the cancelled generations release
            // the engine lock as they unwind, then unload() acquires it and closes
            // the engine.
            teardownScope.launch { runCatching { host.unload() } }
        }
        if (!submitted) {
            // The executor refused the task, so the `then` block above will never
            // run and the teardown would otherwise be silently skipped, leaking
            // the engine. Only reachable if the executor is already shut down —
            // i.e. onDestroy already ran once — so the generations were already
            // stopped by that earlier pass and the native-cancel-first ordering
            // is moot here; both fallback calls are idempotent and non-blocking
            // (safe on the UI thread: cancel() only signals, and the unload is
            // dispatched, not awaited).
            scope.cancel()
            teardownScope.launch { runCatching { host.unload() } }
        }
        // shutdown(), not shutdownNow(): the task submitted just above must still
        // run — it now carries the entire teardown, not just the native cancel.
        // Non-blocking (no awaitTermination), and the worker is a daemon, so a
        // wedged native destructor cannot hold the process open.
        runCatching { nativeCancelExecutor.shutdown() }
    }

    /**
     * Stops every generation, native side first, then runs [then] on the cancel
     * thread.
     *
     * The native cancel is not optional: `Job.cancel()` only unwinds the Kotlin
     * collector, while LiteRT-LM's decode continues on its own native thread. All
     * three callers ([loadModel], [unloadModel], [onDestroy]) go on to close the
     * conversation and engine, which must not happen underneath a live native
     * generation.
     *
     * Non-blocking for the caller — everything that can block is inside the
     * submitted task — so this is safe to call from the UI thread. The ordering
     * that matters (native cancel, *then* Kotlin cancellation, *then* [then]) is
     * sequential inside that one task; it cannot be achieved by ordering the
     * submissions, because `Job.cancel()`/`scope.cancel()` take effect inline
     * while a submitted task still has to be scheduled.
     *
     * @param then extra teardown that must not run until the generations have been
     *   told to stop — [onDestroy] uses it for `scope.cancel()` and the unload.
     * @return whether the task was accepted by the executor. False only after the
     *   executor has been shut down ([onDestroy]), in which case *nothing* in the
     *   task — including [then] — will ever run; [onDestroy] uses this to fall
     *   back rather than silently skip its teardown.
     */
    private fun stopAllGenerations(then: () -> Unit = {}): Boolean {
        // Phase 1 (this thread, lock-free): pin the target and the job set.
        val nativeCancel = host.captureNativeCancel()
        val snapshot = jobs.values.toList()
        jobs.clear()

        // Phase 2 (cancel thread): stop, in order.
        return submitNativeCancel {
            nativeCancel?.invoke()
            for (job in snapshot) {
                job.cancel()
            }
            then()
        }
    }

    /**
     * Hands a blocking native-cancel call to [nativeCancelExecutor].
     *
     * `runCatching` covers `RejectedExecutionException` after [onDestroy] has shut
     * the executor down, and keeps any native throw from escaping the executor
     * thread (where it would reach the default uncaught-exception handler).
     *
     * @return true if the task was accepted (it will run, on the cancel thread);
     *   false if submission failed, meaning [action] will never execute.
     */
    private fun submitNativeCancel(action: () -> Unit): Boolean =
        runCatching {
            nativeCancelExecutor.execute {
                runCatching(action).onFailure { Log.w(TAG, "native cancel failed", it) }
            }
        }.onFailure { Log.w(TAG, "could not submit native cancel", it) }.isSuccess

    /**
     * Launches [body] on [scope] and guarantees `invoke` gets settled even if the
     * coroutine never runs.
     *
     * A bare `scope.isActive` pre-check would be check-then-act: [onDestroy] can
     * cancel the scope between the check and the `launch`, after which the body
     * never executes and nothing ever resolves or rejects `invoke` — the JS
     * promise then hangs for the life of the process. Testing `started` from the
     * completion handler is exact instead of racy: it is set as the coroutine's
     * first statement, so "not started" means the body provably never ran and
     * cannot have settled `invoke` itself. On an already-cancelled scope
     * `invokeOnCompletion` fires synchronously, so the rejection is immediate.
     */
    private fun launchSettling(invoke: Invoke, body: suspend () -> Unit) {
        val started = AtomicBoolean(false)
        val job = scope.launch {
            started.set(true)
            body()
        }
        job.invokeOnCompletion {
            if (!started.get()) {
                runCatching { invoke.reject("plugin has been destroyed") }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Wire mapping
    // -----------------------------------------------------------------------

    private fun GenerateArgs.toHostRequest() = HostRequest(
        requestId = requestId,
        messages = messages.map {
            HostMessage(
                role = it.role,
                text = it.text,
                toolCallId = it.toolCallId,
                toolName = it.toolName,
                argsJson = it.argsJson,
                resultJson = it.resultJson,
            )
        },
        systemPrompt = systemPrompt,
        tools = tools.orEmpty().map {
            HostToolDecl(
                name = it.name,
                description = it.description,
                parametersJsonSchema = it.parametersJsonSchema,
            )
        },
        maxTokens = maxTokens,
        temperature = temperature,
        enableThinking = enableThinking,
        constrainedDecoding = constrainedDecoding,
    )

    /**
     * The `LlmEvent` wire shape from src/models.rs: internally tagged on `type`
     * with snake_case variant names and camelCase fields. `Channel.send` writes
     * the `JSObject` verbatim (`PluginResult(data).toString()` is just
     * `data.toString()`), so what is built here is exactly what Rust
     * deserializes — keep the key names in sync with `LlmEvent`.
     */
    private fun HostEvent.toJSObject(): JSObject = when (this) {
        is HostEvent.TextDelta -> JSObject()
            .put("type", "text_delta")
            .put("text", text)

        is HostEvent.ThinkingDelta -> JSObject()
            .put("type", "thinking_delta")
            .put("text", text)

        is HostEvent.ToolCallEvent -> JSObject()
            .put("type", "tool_call")
            .put("id", id)
            .put("name", name)
            .put("argsJson", argsJson)

        is HostEvent.Usage -> JSObject()
            .put("type", "usage")
            .put("promptTokens", promptTokens)
            .put("completionTokens", completionTokens)

        is HostEvent.Done -> JSObject().put("type", "done")

        is HostEvent.Error -> errorEvent(message)
    }

    private fun errorEvent(message: String): JSObject = JSObject()
        .put("type", "error")
        .put("message", message)

    private fun describe(t: Throwable): String =
        t.message?.takeIf { it.isNotBlank() } ?: t.javaClass.name

    private companion object {
        private const val TAG = "LocalLlm"
    }
}
