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

## Commands

| Command | Description |
|---|---|
| `loadModel(opts)` | Loads a model file into the engine on the requested backend (`auto`/`npu`/`gpu`/`cpu`), returning the backend actually selected. |
| `generate(request, onEvent)` | Runs one generation request, streaming `LlmEvent`s (`text_delta`, `tool_call`, `usage`, `done`, `error`). |
| `cancelGeneration(requestId)` | Cancels an in-progress generation by request id. |
| `unloadModel()` | Unloads the currently loaded model, freeing engine resources. |
| `status()` | Reports whether a model is loaded, its path, and the active backend. |

## Status

The Android side (`LocalLlmPlugin.kt`) is not implemented yet — mobile calls
will fail until that lands. Desktop calls other than `status` return
`Err("UNSUPPORTED_PLATFORM: local-llm is Android-only in v1")` by design.
