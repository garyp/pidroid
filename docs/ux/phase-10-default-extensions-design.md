# Phase 10 Default Extensions — UX Design

Date: 2026-05-21
Status: Reviewed — 2026-05-21. See "UX Review Findings" section below for open items. **Dependency check (2026-05-21):** Phase 8 + Phase 9 Tasks 1–5 complete; Phase 9 Tasks 6–7 (`setTitle`/`setWidget`/etc.) NOT yet implemented — todo-write's live widget gates on Phase 9 Task 7.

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
   Body: "This records an undo checkpoint marker in the session. The history
   is preserved — pi sessions are append-only."
   Buttons: **Undo** (destructive, red) | Cancel
   NOTE: The original body copy ("This will remove the most recent agent turn…
   This cannot be undone.") was aspirational (true rollback). The actual
   implementation is append-only — the body was updated in Task 10 review to
   reflect reality. True branch-based undo (fork()) is a future enhancement.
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
- The checklist is a `setWidget("todo", lines, { placement: "aboveEditor" })`
  widget that Phase 9 renders above the Editor (live view of current items
  while agent works). NOTE: upstream type uses `"aboveEditor"`, not `"above"`.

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
   `ctx.ui.select("Allow web fetch from example.com?", ["Allow once", "Allow for session", "Deny"])`.
   Title: **"Allow web fetch from {domain}?"**
   (No body text — the domain is embedded in the title for brevity.)
   Options: **Allow once** | **Allow for session** | **Deny**
   NOTE: Task 10 review found the original design used `confirm()` with a full
   body paragraph. The implementation correctly uses `select()` (the 3-choice
   API). The title format was also updated from the generic "Allow web fetch?"
   to "Allow web fetch from {domain}?" which is more informative.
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
   f. On success: `ctx.ui.notify("Session shared successfully.", "info")`.
      NOTE: notify type enum is `"info" | "warning" | "error"` — no `"success"` type
      exists in the upstream API. The original design used `"success"` aspirationally;
      Task 9 implementation correctly uses `"info"`. Design updated to match.
   g. On failure: `ctx.ui.notify("Share failed: <error>", { level: "error", duration: 6000 })`.

### Settings

- **Share endpoint URL** — text field in SettingsView (key `shareEndpoint`),
  defaults to `""` (disabled). If empty, `/share` shows
  `ctx.ui.notify("No share endpoint configured. Set one in Settings.", "warning")`.
  NOTE (Task 10 review): The implementation reads the endpoint via
  `pi.getFlag("share-endpoint")` (CLI flag), not from a SettingsView field.
  The warning message currently directs users to use `--share-endpoint` on the
  CLI, which is a terminal-only affordance and feels awkward in a mobile UI.
  TODO (follow-up, out of scope for Phase 10): Add a `shareEndpoint` text field
  to SettingsView so mobile users can configure the share endpoint without the CLI.

---

## Open questions for UX review (Task 10)

These were pre-implementation open questions. Answers resolved during review are
noted inline; unresolved items remain open for future phases.

1. `undo-redo`: Does pi-coding-agent support true session rollback, or does
   `/undo` only append a message?
   **RESOLVED (Task 10):** `/undo` appends a checkpoint marker only. Sessions are
   append-only JSONL. True branch-based undo (fork()) is a future enhancement.
2. `todo-write`: Checklist widget placement — above editor or inline in message
   list only?
   **RESOLVED (Task 6/Task 10):** Both. Widget placement is `"aboveEditor"` (live
   view above Editor) and message renderer renders inline in the message list.
3. `web-fetch`: Should "Allow for session" also be offered as a sticky Rust
   approval (so it survives extension reload)? Currently in-memory only.
   **OPEN:** Still in-memory per session. Persistent Rust-side approval deferred.
4. `session-share`: Is `pi.exec("cat <path>")` the right pattern to read the
   exported JSONL from within an extension? Or should a `read_exported_session`
   RPC command be added?
   **RESOLVED (Task 9):** `pi.exec("cat", [path])` is used. Acceptable for Phase 10;
   a dedicated `read_exported_session` RPC command is deferred.
5. `web-search`: Confirm option A (env injection) for API key access before
   implementation.
   **RESOLVED (Task 8):** Option 4 adopted — `apiKey` passed as a tool parameter.
   No credential API exists on ExtensionAPI in Phase 10.

---

## UX Review Findings — 2026-05-21

Reviewed by: Task 10 agent. All 6 extensions cross-checked against this design doc.

### FIXED in Task 10

1. **todo-write.ts doc comment** — `{ placement: "above" }` corrected to
   `{ placement: "aboveEditor" }` in the file-level JSDoc (line 8). The code
   already used the correct `"aboveEditor"` value; only the comment was stale.

2. **Design doc: `/undo` dialog body** — Original copy "This will remove the most
   recent agent turn…" implied true rollback. Updated to reflect append-only
   semantics matching the implementation.

3. **Design doc: `setWidget` placement** — `"above"` → `"aboveEditor"` in the
   todo-write live checklist card description.

4. **Design doc: `session-share` success notify** — `level: "success"` → `"info"`.
   The upstream API has no `"success"` type. Implementation was already correct;
   design doc updated to match.

5. **Design doc: `web-fetch` confirm → select** — Original design used `confirm()`
   with a body paragraph. Implementation correctly uses `select()` (3-choice API).
   Design doc updated to reflect `select()` with title-embedded domain name.

6. **Design doc: `session-share` settings note** — Added NOTE about `shareEndpoint`
   being CLI-flag-only in Phase 10 (no SettingsView row), and a TODO for a follow-up
   settings field.

### VERIFIED (no changes needed)

- **mobile-defaults**: TODO comment clearly explains upstream API gap
  (`setAutoCompactionEnabled` not on `ExtensionAPI`). No misleading success behavior.
- **undo-redo**: `/undo` title "Undo last turn" matches design. `/redo` "Nothing to
  redo." notify with `"info"` type is correct. `/redo` confirm title "Redo" matches.
- **todo-write**: tool description clear. `todo_list` renderer produces plain-text
  checklist. Widget placement `"aboveEditor"` matches upstream type.
- **web-fetch**: Three-choice `select()` dialog. Domain allowlist correctly populated
  on "Allow for session". HTTPS-only check absent (http also allowed per implementation
  — see DEFERRED #1 below).
- **web-search**: Three providers (Exa, Tavily, Brave) present. Error message names
  the correct env var per provider (`EXA_API_KEY`, `TAVILY_API_KEY`, `BRAVE_API_KEY`).
  `apiKey` parameter approach clearly documented.
- **session-share**: Warning notify when endpoint empty. Confirm dialog shows endpoint
  URL. Success notify uses `"info"` (correct). Flag name `"share-endpoint"` consistent
  between `registerFlag("--share-endpoint", …)` and `getFlag("share-endpoint")`.

### DEFERRED (for future tasks)

1. **web-fetch HTTPS-only**: Design doc says "HTTPS-only validation present" but the
   implementation allows both `http:` and `https:`. The HTTPS-only restriction is
   enforced only for the `session-share` endpoint. Flagged for Task 11 journey tests
   to verify expected behavior (permit http for general fetch or tighten?).

2. **session-share SettingsView row**: `shareEndpoint` has no UI field in SettingsView.
   CLI-flag-only access is awkward on mobile. TODO added to session-share.ts and to
   this doc. Out of scope for Phase 10; add in a future settings-extension task.

3. **undo-redo true rollback**: `/undo` appends a marker, it does not revert history.
   The confirm button says "Undo" but the action is non-destructive checkpoint. This
   may confuse users who expect true undo. Future: fork()-based branch undo.

4. **session-share clipboard copy**: Design doc says "Link copied to clipboard" on
   success. Implementation shows "Session shared successfully." — no clipboard copy.
   The share URL returned by the server is not extracted or copied. Flag for Phase 11
   or a dedicated clipboard-copy task.

### Task 11 (Journey E2E) pre-flight notes

The following test-seam helpers referenced in the Task 11 plan may not exist yet
and will need to be added before journey tests can run:
- `fireMockToolCall(toolName, params)` — not found in current test fixtures
- `setSettingsOverride(key, value)` — not found in current test fixtures
- `isWorkerReady()` — not found in current test fixtures
- `rpcClient` — verify export from `tests/e2e/fixtures/` before Task 11

Recommend Task 11 implementer grep `tests/e2e/fixtures/` and `tests/helpers/` for
these before writing tests, and add any missing helpers first.
