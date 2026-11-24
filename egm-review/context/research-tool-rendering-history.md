# Research: rendering tool UI in old and resumed conversations (2026-11-24)

This is a subagent fact report. It read the pi-coding-agent and pi-durable 1.6.0 tarballs, and the old PiDroid code through `git show` (nothing was checked out).

## pi-coding-agent 1.6.0

### Rendering hooks

- A tool can register `renderCall` / `renderResult` hooks (`docs/extensions.md`; `dist/core/extensions/types.d.ts:536-546`). Each returns a terminal-UI component.
- If a hook is missing or throws, the fallback shows the tool name and the raw text content (`dist/modes/interactive/components/tool-execution.js:228-268`).
- `registerToolRenderer(toolName, next)` can cover tools that aren't registered yet. One example is MCP tools in a resumed session, before their server reconnects (this fixed issue #10285).

### What is stored

The transcript stores `toolCall {id, name, arguments}` and a `ToolResultMessage`:

- `content` is the part the model sees.
- `details` is tool-specific JSON that is never sent to the model.

No rendered UI is ever stored.

### Resume

- **Same path as live.** `renderSessionEntries` rebuilds each tool row from the stored arguments, then updates it with the stored result. The renderer receives `{content, details}`.
- **Missing extension.** If the extension isn't loaded, the generic fallback is used.
- **Old argument shapes.** `prepareArguments` adapts arguments from older sessions.
- **Export.** HTML export reuses the same renderers.

## pi-durable 1.6.0

From `dist/harness/types.d.ts:153-176`, a `ToolExecutionResult` has three channels:

- `output`, for the model;
- `structuredOutput`, for programs (not persisted);
- `details`, for UIs.

The README (line 338) says: "The transcript stores only `output` and `details`." While a tool runs, `api.details(value)` sets its details; the last value set is kept.

## Old PiDroid (`main` and the A2UI branches)

### Tool rows

- `ToolCallBlock` took `renderCall`/`renderResult` string props, but nothing ever supplied them.
- On reload, `messagesFromHistory` rebuilt rows from the arguments and the text result, and ignored `details`.

### Rich UI

Rich UI used separate anchor `custom_message` entries plus A2UI surfaces:

- Surface operations were never persisted.
- On load, `materializeFromHistory()` reset the surfaces and re-ran each extension's factory per anchor entry.
- `reconstructFromHistory` used the first visible entry, overridden by the latest hidden snapshot.
- Compaction of hidden snapshots was opt-in.

### Problems they hit

- **Transcript bloat:** snapshots per change meant 10 toggles produced 11 entries, all shown and all in the model's context.
- **Duplicated UI:** a `display_ui` tool call plus a separate custom message carried the same tree twice.
- **Surface identity:** surfaces were identified by entry id, which caused `surface_reset` and duplicate-surface crashes.
- **Silent filter failure:** a typo in an entry-type string made a filter silently do nothing.
- **Ordering races:** renderers had to be registered before the history fetch, otherwise the fallback flashed.
- **Tool `details` dropped** on reload.
- **Rich tool rendering was never built.**
