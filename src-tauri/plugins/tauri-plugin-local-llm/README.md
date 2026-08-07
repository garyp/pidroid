# tauri-plugin-local-llm

An on-device LLM engine host for Tauri 2.x mobile apps, backed by Android's
LiteRT-LM Kotlin engine. Android-only in v1 (desktop implementations return
`UNSUPPORTED_PLATFORM`, except for `status`, which always reports
`{ loaded: false }` on desktop so callers can poll it unconditionally).

This plugin is intentionally self-contained — it has no dependency on any
host application's code — so it can be extracted to its own repository
without changes.

## Layout

Standard Tauri v2 plugin layout:

- `src/lib.rs` — plugin definition (`init()`), command handlers, `LocalLlmExt`.
- `src/models.rs` — serde wire types shared with `guest-js`.
- `src/desktop.rs` — desktop `LocalLlm` implementation.
- `src/mobile.rs` — mobile `LocalLlm` implementation, forwards to the
  Android plugin class (`app.pidroid.plugins.localllm.LocalLlmPlugin`)
  via `run_mobile_plugin`.
- `guest-js/index.ts` — TypeScript bindings (`@pidroid/plugin-local-llm`
  in the host app's alias config).
- `permissions/default.toml` — default permission set (`local-llm:default`).
- `android/` — independent Gradle library module, wired into the generated app
  by Tauri's build system (`build.rs`'s `.android_path("android")`), not by the
  shadow-dir sync:
  - `src/main/java/app/pidroid/plugins/localllm/LocalLlmPlugin.kt` — the
    `@TauriPlugin` adapter (arg parsing, coroutine dispatch, per-`requestId`
    job registry, `onEvent` serialization). No LiteRT-LM logic.
  - `src/main/java/app/pidroid/plugins/localllm/LiteRtLmEngineHost.kt` — the
    LiteRT-LM adapter (engine + backend fallback, one `Conversation` plus its
    ingested-prefix record, tool declarations, streaming). No Tauri types.
  - `src/main/AndroidManifest.xml` — the GPU **and NPU** `<uses-native-library>`
    entries. `libedgetpu_litert.so` is as load-bearing for NPU as `libOpenCL.so`
    is for GPU: the dispatch library we bundle `dlopen`s the Tensor vendor driver
    itself, and Android's namespace isolation blocks that without the
    declaration. Omitting it does not degrade to a fallback — it aborts the
    process inside `Engine.initialize()`. See that file's comment.
  - `src/main/jniLibs/arm64-v8a/libLiteRtDispatch_GoogleTensor.so` — the Google
    Tensor NPU dispatch library. **Gitignored and not committed**; fetched at
    build time by the repo-level `scripts/fetch-npu-runtime.sh` (run via the
    `android:fetch-npu-runtime` npm script and the `pre-android:*` hooks).
    Library-module `jniLibs` merge into the consuming app and land in
    `nativeLibraryDir`, which is where `LiteRtLmEngineHost` points `Backend.NPU`.
    The app module must set `packaging { jniLibs { useLegacyPackaging = true } }`
    or the library is never extracted from the APK for LiteRT's directory walk to
    find. Design + root cause:
    `docs/superpowers/specs/2026-08-03-tensor-npu-runtime-bundling-design.md`.
    (This script is the one PiDroid-side piece that would travel with the plugin
    on extraction.)

## LiteRT-LM binding

| | |
|---|---|
| Maven artifact | `com.google.ai.edge.litertlm:litertlm-android:0.14.0` (pinned, not `latest.release`) |
| Version chosen | latest on Google Maven as of 2026-07-24 |
| API read from | `google-ai-edge/LiteRT-LM` tag **`v0.14.0`**, `kotlin/java/com/google/ai/edge/litertlm/*.kt`, cross-checked against the published AAR's `classes.jar` with `javap`. Exception: `Capabilities` (Task 4b, speculative-decoding introspection) — its `.kt` source was unavailable in that task's sandbox, so it was read **only** from `javap -v -p` on the decompiled `classes.jar` (`com/google/ai/edge/litertlm/Capabilities.class`), confirming the public surface `Capabilities(modelPath: String)` / `hasSpeculativeDecodingSupport(): Boolean` / `close()` and that it carries no `@ExperimentalApi` annotation. |
| Native ABIs shipped | `arm64-v8a`, `x86_64` (no `armeabi-v7a` — 32-bit ARM devices are unsupported; the x86_64 emulator is supported) |

**Toolchain: the project is on K2 (KGP 2.4.x). This is required at RUNTIME, not
just compile time — the earlier `-Xskip-metadata-version-check`-on-KGP-1.9.25
approach compiled fine but crashed on-device.**

The AAR's classes are compiled by Kotlin 2.3.x (`@Metadata(mv = [2, 3, 0])`,
verified with `javap`), while tauri-cli's generated Android project historically
pinned `kotlin-gradle-plugin:1.9.25` (alongside AGP 8.11.0). A Kotlin 1.9
compiler rejects 2.x metadata, so this module carried `-Xskip-metadata-version-check`.
That flag made the build succeed and was once documented here as "sufficient" —
but that was only ever verified at **compile time**; huggingface was unreachable
in the authoring sandbox, so `generate` never ran on a device.

**It is NOT sufficient at runtime.** The first real on-device `generate` (2026-07-25)
crashed the app:

```
java.lang.NoSuchMethodError: No static method close$default(
  Lkotlinx/coroutines/channels/SendChannel;Ljava/lang/Throwable;ILjava/lang/Object;)Z
  in class Lkotlinx/coroutines/channels/SendChannel;
  at com.google.ai.edge.litertlm.Conversation$JniMessageCallbackImpl.onDone(Conversation.kt:384)
```

litert-lm (Kotlin 2.3) emits the interface default-arg synthetic as a
static-on-interface method (`invokestatic InterfaceMethod SendChannel.close$default`);
coroutines <= 1.10.2 (older Kotlin) place it in `SendChannel$DefaultImpls`, so the
call resolves to nothing and the process dies when a generation completes. Only
coroutines **1.11.0** (built with K2, `-Xjvm-default=all-compatibility`) exposes it
on the interface — and 1.11.0's transitive kotlin-stdlib carries Kotlin-2.2
metadata a 1.9 compiler cannot model. So the runtime fix forces the whole project
onto K2. The `-Xskip-metadata-version-check` flag is consequently gone (K2 reads
the 2.3 metadata natively).

**How the K2 bump is applied** (see `scripts/sync-android-sources.sh`), given
tauri-cli offers no hook and its own Android Gradle modules aren't K2-ready in the
2.11.5 release we pin:

1. **KGP pin**: the script `sed`s `gen/android/build.gradle.kts` to
   `kotlin-gradle-plugin:2.4.10` (compatible with the generated AGP 8.11.0 / Gradle
   8.14.3 — no AGP/Gradle bump needed), failing loudly if the expected line is
   absent.
2. **Vendored third-party modules**: `:tauri-android`, `tauri-plugin-deep-link`, and
   `tauri-plugin-opener` still use the `kotlinOptions {}` String DSL that K2 rejects.
   Upstream migrated only `:tauri-android` (tauri PR #15694, unreleased as of 2.11.5)
   and hasn't touched deep-link/opener. So the script copies each out of the
   read-only cargo registry into a gitignored vendored tree, rewrites `kotlinOptions`
   → `compilerOptions`, and repoints the Gradle projects via a generated
   `k2-vendor.gradle` hooked into the root `settings.gradle`. Idempotent and
   version-agnostic; the patch no-ops once a module is already migrated.

**Remove all of this once a released Tauri + plugins-workspace ship the
`compilerOptions` migration** — then the vendoring block, `k2-vendor.gradle` hook,
and (eventually) the KGP `sed` become unnecessary.

**`androidx.appcompat` must be declared by the module.** `:tauri-android` declares
appcompat with `implementation`, not `api`, so it is not exported to plugin modules.
Any plugin overriding `Plugin.onDestroy(activity: AppCompatActivity)` must declare
`androidx.appcompat:appcompat` itself or fail with `Unresolved reference:
AppCompatActivity`. Same as the vendored sibling plugins (deep-link 2.4.9).

### Deliberate gaps

- **`maxTokens` is ignored.** LiteRT-LM 0.14.0 has no per-request output-token
  cap: `EngineConfig.maxNumTokens` is the whole KV-cache size fixed at engine
  creation, and `SamplerConfig` only exposes topK/topP/temperature/seed. The
  field stays on the wire for forward compatibility.
- **`temperature` pins topK/topP.** `SamplerConfig`'s `topK` and `topP` have no
  defaults, so honouring a temperature necessarily overrides the model's own
  sampling defaults with topK 40 / topP 0.95. Omitting temperature keeps the
  engine defaults entirely.
- **`usage` token counts are approximate.** `Conversation.getTokenCount()`
  reports cumulative KV-cache size, so `promptTokens` is the context entering
  the turn and `completionTokens` is everything the turn added (prefill +
  decode). The exact split needs the experimental `enableBenchmark` flag.
- **Tool-call ids are synthesized** (`"<requestId>:<n>"`): LiteRT-LM's `ToolCall`
  carries only a name and arguments.

## Commands

| Command | Description |
|---|---|
| `loadModel(opts)` | Loads a model file into the engine on the requested backend (`auto`/`npu`/`gpu`/`cpu`), returning the backend actually selected (and, best-effort, whether the model supports speculative decoding — see below). |
| `generate(request, onEvent)` | Runs one generation request, streaming `LlmEvent`s (`text_delta`, `tool_call`, `usage`, `done`, `error`). |
| `cancelGeneration(requestId)` | Cancels an in-progress generation by request id. |
| `unloadModel()` | Unloads the currently loaded model, freeing engine resources. |
| `status()` | Reports whether a model is loaded, its path, the active backend, and (best-effort) speculative-decoding support. |

### Speculative decoding (MTP)

`loadModel(opts)` accepts an optional `speculativeDecoding?: "auto" | "on" | "off"`
(default `"auto"`), which maps directly onto LiteRT-LM's
`ExperimentalFlags.enableSpeculativeDecoding: Boolean?` — a **process-global**
flag read only at `Engine` creation (never at `Conversation` creation), so it
is (re-)set immediately before every backend-fallback attempt's
`Engine.initialize()` call, the same set-before-create discipline the host
already used for `enableConversationConstrainedDecoding`.

- **`"auto"`** (default): leaves the flag at `null` — "use the model's
  default." Unchanged behaviour from before this option existed.
- **`"on"`**: force-enables it (`true`). If the loaded model file has no MTP
  (multi-token prediction) head, upstream throws inside `Engine.initialize()`
  — this surfaces as a normal `loadModel` rejection (the informative early
  failure), not a silent no-op.
- **`"off"`**: force-disables it (`false`).

Both `loadModel`'s response and `status()` additionally report
`supportsSpeculativeDecoding?: boolean`, introspected from the model *file*
itself (independent of engine/backend) via LiteRT-LM's public `Capabilities`
wrapper (`Capabilities(modelPath).use { it.hasSpeculativeDecodingSupport() }`).
This is purely informational best-effort telemetry — it never gates
`loadModel` succeeding, and is simply omitted from the response if the probe
itself fails.

**`"on"` + `backend: "auto"` interaction (fix round 1).** Whether a model
carries an MTP head is a property of the model *file*, not of which backend
executes it, so with `backend: "auto"` (`npu → gpu → cpu`) an unsupported
model would otherwise fail `Engine.initialize()` identically on all three
attempts — burning up to 3× the documented ~10s init cost before surfacing an
outcome that was already determined before the first attempt. To avoid that,
`speculativeDecoding: "on"` runs the `Capabilities` probe once *before* the
backend loop and fails fast (before any `Engine.initialize()` call) on a
definite "unsupported." A probe *failure* (introspection itself broke, not
"unsupported") does not fail fast — it falls through and lets
`Engine.initialize()` remain the authoritative check, so a broken probe can
never block an otherwise-working `"on"` load. See `LiteRtLmEngineHost.load`'s
KDoc for the full reasoning, including the explicit assumption that
MTP support is backend-independent (inferred from the Kotlin/JNI surface;
the native implementation was not inspectable) and why the alternative —
classifying `Engine.initialize()`'s thrown exception instead of a separate
probe — was rejected as unreliable (LiteRT-LM's JNI layer throws one generic
`LiteRtLmJniException` with no distinguishable subclass/code/message pattern
for "unsupported" vs. any other init failure).

**Model support is the exception, not the rule.** Most on-device conversions
in the community (e.g. typical `litert-community/*` repacks) do not carry an
MTP head and will report `supportsSpeculativeDecoding: false` — passing
`"on"` for one of these will fail `loadModel`. Official Google-published Gemma
LiteRT-LM builds are the ones more likely to include an MTP head; check
`supportsSpeculativeDecoding` (or just try `"auto"`, which never fails on
this account) before assuming `"on"` will work for a given model file.

## Conversation-state mapping

pi-ai sends the full message history every request; a LiteRT-LM `Conversation`
holds KV-cache state. `LiteRtLmEngineHost` keeps one live conversation plus a record
of the prefix it has ingested:

- **Fast path** — the incoming history extends that prefix and the conversation
  was built from the same system prompt / tool set / sampling config: only the
  delta is sent (one user turn, or all pending tool results combined into a
  single `Message.tool`).
- **Rebuild** — anything else (edited history, changed tools, new session, a
  delta that is not expressible as one send): the conversation is closed and
  replayed, with all but the final message passed as
  `ConversationConfig.initialMessages` (prefilled without generating, since
  `Conversation.sendMessage*` is its only way to add a turn and it always
  generates; `Session.runPrefill` can append silently but `Session` has no
  templating or tool support).

Positions where the *engine* produced the reply are matched by role rather than
content, since there is no guarantee the caller re-serializes them byte for byte.
One such position absorbs up to *N* consecutive assistant messages, where *N* is
how many the engine's turn actually produced (one per tool call, or one for a
text-only turn) — the flat `LlmMessage` shape carries at most one tool call, so a
turn with parallel tool calls comes back as several assistant messages.

**Guarantee, precisely.** A *content* mismatch on any caller-supplied message
costs a replay, never a wrong answer. The role-matched engine positions are
weaker: an assistant message the caller inserted at exactly such a position,
within the recorded count, would be treated as the engine's own output and not
re-sent. The count bound is what keeps that from being unbounded — without it,
*any* run of injected assistant messages would be skipped silently. Adapters must
therefore not synthesize assistant messages the engine did not produce; a history
containing more assistant messages at a position than the engine emitted falls
back to a replay, which is safe.

**Reasoning content the caller never replays back.** Field report: `nativeSendMessageAsync` threw
`INTERNAL: The new rendered template string does not start with the previous rendered template
string` on the append immediately following a turn whose answer opened with thinking — reproducing
via two different mechanisms depending on the loaded artifact, and PiDroid ships both kinds:

- **Stripped-template** (`litert-community`'s defaults): the model emits `<think>…</think>` as
  literal inline answer text — real reasoning or an empty stub, **regardless of
  `enable_thinking`**, since a stripped template never reads that variable. `response-text-scanner.ts`
  splits it into a `ThinkingContent` block that `request-mapping.ts`'s `mapAssistantMessage` drops
  entirely on replay.
- **Jinja-preserving** — including `gbpeck/Qwen3-0.6B-litertlm-jinja`, the entry PiDroid's own
  catalog actually ships for Qwen3 0.6B (`src/local-llm/catalog.ts`): the same reasoning instead
  rides LiteRT-LM's separate "thought" channel, never touching `Content.Text`, but is dropped from
  replay the same way once `event-adapter.ts` turns it into `ThinkingContent`.

Either way the next turn's reported content for that position is missing something the KV cache
actually holds. Two guards, in order: (1) `LiteRtLmEngineHost` records both the exact text it
streamed per engine turn (`IngestedEntry.EngineTurn.rawText`) and whether any wire chunk carried
non-empty channel data (`EngineTurn.hadChannelContent`); `appendPlan` refuses the fast path
unconditionally on the latter (no text to compare a channel against) or on a `rawText` mismatch —
proactive, and the fix that actually avoids the error; (2) `generate()` still recognizes this one
native failure signature (`isAppendPrefixMismatch`, message-matched since `LiteRtLmJniException`
carries no error code) and retries once via a forced rebuild as a backstop for whatever (1) doesn't
anticipate. Both are safe to retry the whole request rather than resume mid-stream, since
LiteRT-LM's own check runs before any token is decoded ("Failed to start nativeSendMessageAsync").
Expect (1), not (2), to be what actually fires — essentially every turn on a thinking-capable
Qwen3 catalog entry, stripped or jinja-preserving, opens with at least an empty thinking block.

### Tool results

Order is the contract. `toolCallId` is carried on the wire and used in
`messageKey` (so changing it invalidates the cached prefix) but is **not** used to
route results — LiteRT-LM's `Content.ToolResponse` is keyed by tool *name*, and its
`ToolCall` has no id at all. When a turn produces several tool calls, send the
results back in the same order the `tool_call` events arrived. Consecutive
`toolResult` messages are folded into one `Message.tool` on both the append and
the rebuild path, so the rendered prompt is identical either way.

## Status

The Android side is implemented (`android/`), but has **not yet been exercised on
a device or emulator** — that is the next task. Desktop calls other than `status`
return `Err("UNSUPPORTED_PLATFORM: local-llm is Android-only in v1")` by design.
