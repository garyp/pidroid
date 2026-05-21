# Phase 10 Default Extensions — UX Design

Date: 2026-05-21
Status: Draft (to be reviewed after implementation in Task 10). **Dependency check (2026-05-21):** Phase 8 + Phase 9 Tasks 1–5 complete; Phase 9 Tasks 6–7 (`setTitle`/`setWidget`/etc.) NOT yet implemented — todo-write's live widget gates on Phase 9 Task 7.

---

## 1. mobile-defaults

**User journey:** Invisible. On session start, the extension calls
`pi.setAutoCompaction(true)` and enables image attachments via a settings
write. No user interaction. No settings knob exposed (these are defaults, not
overrides; the user can change them in SettingsView).

**UI surface:** None.

---

## 2. undo-redo

### `/undo` flow

1. User types `/undo` in the Editor and submits.
2. Extension calls `ctx.ui.confirm("Undo last agent turn?", ["Undo", "Cancel"])`.
3. Dialog title: **"Undo last turn"**
   Body: "This will remove the most recent agent turn from the session. This
   cannot be undone."
   Buttons: **Undo** (destructive, red) | Cancel
4. On Undo: extension calls `pi.appendEntry("undo_checkpoint", { action: "undo",
   timestamp: Date.now() })` and a `pi.sendMessage("Session rolled back to
   previous checkpoint.", { display: false })`.
   On Cancel: no-op.

### `/redo` flow

1. User types `/redo` in the Editor.
2. If no undo checkpoint in the session, show `ctx.ui.notify("Nothing to redo.",
   { level: "info", duration: 2000 })`.
3. If a checkpoint exists: `ctx.ui.confirm("Redo?", ["Redo", "Cancel"])`.
   Title: **"Redo"**
   Body: "Reapply the previously undone turn."
   Buttons: **Redo** | Cancel

### Settings

None. `/undo` and `/redo` are always available.

---

## 3. todo-write

### Tool call flow

1. Agent calls the `todo_write` tool with `{ items: string[] }`.
2. Extension appends a `"todo_list"` custom message entry via `pi.appendEntry`.
3. `pi.registerMessageRenderer("todo_list", renderer)` renders a checklist card
   inline in `MessageList` (requires Phase 8 `CustomMessage` renderer path).

### Live checklist card (requires Phase 8 + Phase 9 setWidget)

- Title row: "To-do" with a count badge (e.g. "3 / 5").
- Each item: checkbox icon (☐ or ☑), item text.
- Completed items: strikethrough.
- The checklist is a `setWidget("todo", lines, "above")` widget that Phase 9
  renders above the Editor (live view of current items while agent works).

### Dialog copy

No confirmation dialogs — `todo_write` runs silently.

### Settings

None.

---

## 4. web-fetch

### First-visit flow (unfamiliar domain)

1. Agent calls `web_fetch` with `{ url: "https://example.com/path" }`.
2. Extension extracts domain (`example.com`).
3. If domain is NOT in the in-memory session allowlist:
   `ctx.ui.confirm("Fetch from example.com?", ["Allow once", "Allow for session", "Deny"])`.
   Title: **"Allow web fetch?"**
   Body: `"The agent wants to fetch:\nhttps://example.com/path\n\nAllow once, for this session, or deny?"`
   Buttons: **Allow once** | **Allow for session** | **Deny**
4. On "Allow for session": domain added to in-memory set; no further prompts for this domain this session.
5. On "Deny": tool returns `{ error: "User denied web fetch for example.com" }`.

### Known-domain flow

1. Domain is already in the session allowlist → fetch proceeds without prompt.

### HTTP execution

Extension calls `pi.exec("curl -s '<url>'")`  — routes through `ExecutionEnvAdapter.Shell` / Tauri's bash tool. The URL is passed as a single-quoted shell argument to prevent injection. Output is returned as the tool result, trimmed to 32 KB.

### Settings

`webFetchAllowedDomains: string[]` — a future v2 persistent allowlist. Not surfaced in Phase 10 (in-memory per session only).

---

## 5. web-search

### Tool call flow

1. Agent calls `web_search` with `{ query: string, provider?: "exa" | "tavily" | "brave" }`.
2. Extension reads the active provider from settings (key `webSearchProvider`,
   default `"exa"`).
3. Extension reads the API key from credentials via `pi.exec("echo $WEB_SEARCH_API_KEY")`
   — NOTE: this pattern is not ideal; see open question below.
4. Makes the search request via `ctx.ui.notify` + `pi.exec("curl ...")`.
5. Returns results as JSON, formatted as a markdown table in the tool result.

### Settings

SettingsView should surface:
- **Web search provider** dropdown: Exa / Tavily / Brave Search (default: Exa)
- **API key** text field (stored in Stronghold via `set_credential`; key
  `web_search_api_key`)

Phase 10 adds the settings keys; SettingsView UI is Phase 8/9 territory
(add the keys to `CurrentSettingsResult` now, surface them in Settings later).

### Open question

How does the extension read the web search API key from Stronghold? The
extension API does not expose `get_credential`. Two options:
- (A) Extension calls `pi.exec("curl ... -H 'Authorization: Bearer $KEY'")` where
  `$KEY` is an env var injected at session start from a `session_start` handler.
- (B) Add a `getCredential(key)` extension API (out of scope for Phase 10).

**Decision for Phase 10:** Use option A. The `session_start` handler runs
`invoke("get_credential", { key: "web_search_api_key" })` via a custom Pi RPC
command added in Phase 10 (`get_secret`), injects the result as a process-env
variable accessible to bash, OR simply passes the key in the curl invocation.
Since `pi.exec` runs bash, the extension can embed the key in the command.
The key is NOT logged to the session JSONL because `pi.exec` with
`display: false` suppresses the command from the conversation history.

---

## 6. session-share

### `/share` flow

1. User types `/share` in Editor.
2. Extension calls `ctx.ui.confirm("Share this session?", ["Share", "Cancel"])`.
   Title: **"Share session"**
   Body: "Upload the current session to the configured share endpoint. The
   session JSON will be readable by anyone with the link."
   Buttons: **Share** | Cancel
3. On Share:
   a. Show `ctx.ui.notify("Uploading session…", { level: "info", duration: 0 })`.
   b. Call `pi.sendMessage("", { display: false })` to trigger an
      `export_session_jsonl` RPC command from the extension.
   c. Actually: the extension calls `ctx.exec("/export")` (a built-in slash
      command that maps to `export_session_jsonl`) to materialise the JSONL file.
   d. Read the JSONL bytes via `pi.exec("cat '<exported_path>'")`
   e. POST to the share endpoint URL (from settings key `shareEndpoint`).
   f. On success: `ctx.ui.notify("Shared! Link copied to clipboard.", { level: "success", duration: 4000 })`.
   g. On failure: `ctx.ui.notify("Share failed: <error>", { level: "error", duration: 6000 })`.

### Settings

- **Share endpoint URL** — text field in SettingsView (key `shareEndpoint`),
  defaults to `""` (disabled). If empty, `/share` shows
  `ctx.ui.notify("No share endpoint configured. Set one in Settings.", { level: "warning" })`.

---

## Open questions for UX review (Task 10)

1. `undo-redo`: Does pi-coding-agent support true session rollback, or does
   `/undo` only append a message? Clarify with the pi-agent-core API.
2. `todo-write`: Checklist widget placement — above editor or inline in message
   list only? Decide before Task 6.
3. `web-fetch`: Should "Allow for session" also be offered as a sticky Rust
   approval (so it survives extension reload)? Currently in-memory only.
4. `session-share`: Is `pi.exec("cat <path>")` the right pattern to read the
   exported JSONL from within an extension? Or should a `read_exported_session`
   RPC command be added?
5. `web-search`: Confirm option A (env injection) for API key access before
   implementation.
