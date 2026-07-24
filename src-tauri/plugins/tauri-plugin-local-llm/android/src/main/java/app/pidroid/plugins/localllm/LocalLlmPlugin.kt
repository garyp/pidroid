// tauri-plugin-local-llm — Android implementation.
//
// Deliberately self-contained: no PiDroid-specific imports or references.
// Everything this plugin needs comes from the Android SDK, kotlinx.coroutines,
// the LiteRT-LM Kotlin API (via LlmEngineHost) and the Tauri Android core
// (`app.tauri.*`, provided by the `:tauri-android` Gradle project every Tauri
// Android app/plugin depends on).
//
// This class is only the adapter: it parses `Invoke` args into the Tauri-free
// shapes LlmEngineHost speaks, moves the work off the IPC thread, owns the
// per-request `Job` registry, and serializes `HostEvent`s onto the `onEvent`
// channel in the wire shape frozen in src/models.rs. All engine and
// conversation-state logic lives in LlmEngineHost.kt.
package app.pidroid.plugins.localllm

import android.app.Activity
import android.content.Context
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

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
    // single Activity instance, and LlmEngineHost only needs the context to
    // resolve applicationInfo.nativeLibraryDir for the NPU backend.
    private val appContext: Context = activity.applicationContext

    private val host = LlmEngineHost(appContext)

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

    // -----------------------------------------------------------------------
    // Commands
    // -----------------------------------------------------------------------

    /**
     * Resolves only once the engine is up, because the caller needs the
     * `activeBackend` that actually initialized. Upstream documents
     * `Engine.initialize()` at up to ~10 s, hence the dispatch off the IPC
     * thread.
     */
    @Command
    fun loadModel(invoke: Invoke) {
        val args = invoke.parseArgs(LoadModelArgs::class.java)
        scope.launch {
            try {
                val activeBackend = host.load(args.modelPath, args.backend, args.cacheDir)
                invoke.resolve(JSObject().put("activeBackend", activeBackend))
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

        // Replacing an in-flight job for the same requestId would leave two
        // coroutines writing one channel; cancel the old one first.
        jobs.remove(request.requestId)?.cancel()

        val job = scope.launch {
            try {
                host.generate(request) { event -> channel.send(event.toJSObject()) }
            } catch (cancelled: CancellationException) {
                // Terminal event for the cancelled stream. Emitted here rather
                // than in the host so it also covers cancellation that happens
                // before the host's body ever runs (e.g. while it is still
                // waiting for the engine lock). `Channel.send` is not a
                // suspending call, so it works fine from a cancelled coroutine.
                channel.send(errorEvent("cancelled"))
            }
        }
        jobs[request.requestId] = job
        job.invokeOnCompletion { jobs.remove(request.requestId, job) }

        invoke.resolve()
    }

    @Command
    fun cancelGeneration(invoke: Invoke) {
        val args = invoke.parseArgs(CancelGenerationArgs::class.java)
        // Native side first: cancelProcess() unblocks the JNI callback so the
        // collector actually unwinds. Cancelling only the Job would leave the
        // native decode running to completion. The host ignores the call unless
        // this really is the request it is generating.
        host.requestNativeCancel(args.requestId)
        jobs.remove(args.requestId)?.cancel()
        // Synchronous: cancellation must not queue behind the generation it is
        // trying to stop, and both calls above are non-blocking.
        invoke.resolve()
    }

    @Command
    fun unloadModel(invoke: Invoke) {
        // Cancel first, then unload: `host.unload()` waits on the same lock a
        // running generation holds, so without this it would block until the
        // generation finished on its own.
        cancelAllJobs()
        scope.launch {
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
     * Answered on the calling thread. [LlmEngineHost.status] is deliberately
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
        invoke.resolve(result)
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
        cancelAllJobs()
        scope.cancel()
        // Off the main thread and on a live scope. Ordering works out on its
        // own: the cancelled generations release the engine lock as they unwind,
        // then unload() acquires it and closes the engine.
        teardownScope.launch { runCatching { host.unload() } }
    }

    /**
     * Stops every generation, native side included.
     *
     * The `requestNativeCancelAll()` is not optional: `Job.cancel()` only
     * unwinds the Kotlin collector, while LiteRT-LM's decode continues on its own
     * native thread. Both callers ([unloadModel] and [onDestroy]) go on to close
     * the conversation and engine, which must not happen underneath a live
     * native generation.
     */
    private fun cancelAllJobs() {
        host.requestNativeCancelAll()
        for (job in jobs.values) {
            job.cancel()
        }
        jobs.clear()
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
}
