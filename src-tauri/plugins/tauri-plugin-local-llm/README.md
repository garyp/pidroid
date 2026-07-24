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
  - `src/main/java/app/pidroid/plugins/localllm/LlmEngineHost.kt` — the
    LiteRT-LM adapter (engine + backend fallback, one `Conversation` plus its
    ingested-prefix record, tool declarations, streaming). No Tauri types.
  - `src/main/AndroidManifest.xml` — the GPU `<uses-native-library>` entries.

## LiteRT-LM binding

| | |
|---|---|
| Maven artifact | `com.google.ai.edge.litertlm:litertlm-android:0.14.0` (pinned, not `latest.release`) |
| Version chosen | latest on Google Maven as of 2026-07-24 |
| API read from | `google-ai-edge/LiteRT-LM` tag **`v0.14.0`**, `kotlin/java/com/google/ai/edge/litertlm/*.kt`, cross-checked against the published AAR's `classes.jar` with `javap` |
| Native ABIs shipped | `arm64-v8a`, `x86_64` (no `armeabi-v7a` — 32-bit ARM devices are unsupported; the x86_64 emulator is supported) |

**Toolchain requirement.** The AAR's classes are compiled by Kotlin 2.3.x
(`@Metadata(mv = [2, 3, 0])`), while Tauri's generated Android project pins
`kotlin-gradle-plugin:1.9.25`. A Kotlin 1.9 compiler rejects 2.x metadata
outright, and no published litertlm version avoids this (even 0.8.0 is
`mv = [2, 2, 0]`). `android/build.gradle.kts` therefore passes
`-Xskip-metadata-version-check` and excludes `kotlin-reflect` (only needed for
the `ToolSet` reflection path, which this plugin never uses, and whose
transitive `kotlin-stdlib:2.2.21` would otherwise win Gradle's version
conflict). If that is not enough, raise the project's Kotlin Gradle plugin to
>= 2.3.0 — see the comment block in `android/build.gradle.kts`.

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
| `loadModel(opts)` | Loads a model file into the engine on the requested backend (`auto`/`npu`/`gpu`/`cpu`), returning the backend actually selected. |
| `generate(request, onEvent)` | Runs one generation request, streaming `LlmEvent`s (`text_delta`, `tool_call`, `usage`, `done`, `error`). |
| `cancelGeneration(requestId)` | Cancels an in-progress generation by request id. |
| `unloadModel()` | Unloads the currently loaded model, freeing engine resources. |
| `status()` | Reports whether a model is loaded, its path, and the active backend. |

## Conversation-state mapping

pi-ai sends the full message history every request; a LiteRT-LM `Conversation`
holds KV-cache state. `LlmEngineHost` keeps one live conversation plus a record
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
content, and one such position absorbs a run of consecutive assistant messages —
the flat `LlmMessage` shape carries at most one tool call, so a turn with
parallel tool calls comes back as several assistant messages. A mismatch is
always safe: it costs a replay, never a wrong answer.

## Status

The Android side is implemented (`android/`), but has **not yet been exercised on
a device or emulator** — that is the next task. Desktop calls other than `status`
return `Err("UNSUPPORTED_PLATFORM: local-llm is Android-only in v1")` by design.
