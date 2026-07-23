# Slash Commands

How pi-coding-agent's interactive-mode slash commands map onto PiDroid. Read this before adding or removing any entry in `src/ui/slash-command-router.ts`, or when reasoning about whether a given pi feature is reachable in PiDroid.

**Related docs:** `docs/superpowers/specs/2026-05-21-slash-commands.md` (forward-looking decisions about which unimplemented commands to add).

---

## Overview

pi's TUI dispatches typed slash commands in `node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/interactive-mode.js` (handlers at lines ~1949–2066). PiDroid does **not** inherit those handlers — the TUI's `InteractiveMode` class is never loaded; PiDroid's React UI talks to `AgentSession` and `AgentSessionRuntime` directly via Pi RPC (`src/pi-rpc/types.ts`).

This gives PiDroid three options for each pi command:

1. **Implement as a typed slash command** in PiDroid (`src/ui/slash-command-router.ts`). Chosen when typing is faster than UI.
2. **Surface via UI** (button, sheet, list-row action). Chosen when the action is touch-friendly. The underlying Pi RPC is usually the same one pi's TUI calls.
3. **Not implement.** Chosen when Android's platform UX already covers it, the modality doesn't fit (no physical keyboard), or the command is pi-TUI cosmetic.

The decision rubric is in the spec doc linked above.

### Dispatch in PiDroid

- Typed slash commands: parsed by `routeSlashCommand` in `src/ui/slash-command-router.ts`. Returns a discriminated `SlashCommandAction` that `ChatView.tsx` then executes (RPC call, synthetic assistant message, skill expansion, etc.).
- UI affordances: per-feature components in `src/ui/` (`SettingsView.tsx`, `SessionsView.tsx`, `ChatView.tsx`) call Pi RPC commands listed in `src/pi-rpc/types.ts`.
- Extension-registered commands: collected from `get_commands` RPC and presented in `SlashCommandDropdown.tsx`; passed through to the worker via `send_prompt`.

---

## Complete Mapping

| pi command | What it does in pi (TUI) | Status in PiDroid | PiDroid mechanism |
|---|---|---|---|
| `/help` | Lists known commands. | Slash | `routeSlashCommand` returns `show_message` with a list built from `get_commands` (`slash-command-router.ts:55`). |
| `/clear` (alias of `/new`) | Starts a fresh session. | Slash | `routeSlashCommand` returns `new_session` → worker `new_session` RPC (`slash-command-router.ts:66`). |
| `/new` | `handleClearCommand()`: clears agent context and starts a new session. | UI | "New session" action in `SessionsView`. Same `new_session` RPC. |
| `/skill:<name> [args]` | (PiDroid-specific) | Slash | `routeSlashCommand` returns `run_skill`; `ChatView` fetches `get_skill_content`, expands template via `expandSkillTemplate`, sends as prompt (`slash-command-router.ts:77`). Pi exposes skills differently in its TUI; this prefix form is PiDroid's. |
| `/settings` | Opens settings overlay. | UI | Navigation to `SettingsView.tsx`. |
| `/scoped-models` | Per-project model overrides UI. | Not implemented | `SettingsManager` plumbing exists (global/project scopes are primed during worker boot at `src/agent/worker.ts:246-247`). Deferred — see spec §3.2. |
| `/model [search]` | `showModelSelector(...)`. | UI | Model picker in `SettingsView`. Backed by `cycle_model`, `get_available_models`, `set_model` RPCs (`src/pi-rpc/types.ts:22, 74, 76`). |
| `/export [path]` | Exports session to JSONL/HTML. | UI | `SessionsView` long-press action. RPCs: `export_session_jsonl` and `export_html` (`src/pi-rpc/types.ts:51-53`). |
| `/import [path]` | Imports a session from a file. | Not implemented | Planned (spec §3.1, Phase B). Requires new `import_session_jsonl` RPC; `SessionManager` has the underlying read. |
| `/share` | Exports to HTML and uploads as a **GitHub gist** via the `gh` CLI (`spawnSync("gh", ["auth", "status"])` then `gh gist create`). | Covered by `/export` | The share intent is delivered by the **Export** action, not a dedicated `/share`: `export_session_jsonl` exports canonical JSONL and hands it to Android's `ACTION_SEND` share sheet (falling back to a file on desktop). A standalone `/share` extension was tried and removed as redundant — see [decision 2026-07-19](../superpowers/decisions/2026-07-19-remove-redundant-share-extension.md). The `gh`-CLI gist path is not viable on Android. |
| `/copy` | `handleCopyCommand()`: copies the last assistant message to the system clipboard via node's `copyToClipboard()`. | Not implemented | Planned (spec §3.1, Phase A). PiDroid implementation uses Tauri's clipboard plugin / `navigator.clipboard.writeText`. |
| `/name [new name]` | Sets / shows the session name. | UI | Rename action in `SessionsView`. RPC: `set_session_name` (`src/pi-rpc/types.ts:39`). |
| `/session` | Opens session list overlay. | UI | `SessionsView.tsx`. RPC: `list_sessions` (`src/pi-rpc/types.ts:45`). |
| `/fork` | `showUserMessageSelector()`: pick an entry to fork from. | UI | Long-press action in `SessionsView` / `SessionTree.tsx`. RPC: `fork` with `entryId` and `position` (`src/pi-rpc/types.ts:37`). |
| `/clone` | `handleCloneCommand()`: forks current session at the leaf. | UI | Long-press action in `SessionsView`. RPC: `clone` (`src/pi-rpc/types.ts:33`). |
| `/tree` | `showTreeSelector()`: tree view of the session graph. | UI | `SessionTree.tsx` view in `SessionsView`. No slash equivalent. |
| `/compact [instructions]` | Runs compaction. | UI | Button bound to `compact` RPC (`src/pi-rpc/types.ts:41`). Auto-compaction toggle exposed via `set_auto_compaction`. |
| `/login` | `showOAuthSelector("login")`: lets user pick a provider to authenticate. | UI | OAuth provider rows in `SettingsView.tsx`. **PiDroid uses its own OAuth implementation** (`src/oauth/`), not pi's — pi's `/login` flow targets the TUI and doesn't fit mobile. Worker mirrors active provider via `set_active_provider` RPC (`src/pi-rpc/types.ts:87`). |
| `/logout` | `showOAuthSelector("logout")`. | UI | OAuth provider row "Sign out" action in `SettingsView.tsx`. PiDroid-owned implementation (deletes credentials via Tauri test-seam or Stronghold APIs). |
| `/changelog` | Renders pi-coding-agent's `CHANGELOG.md` from the installed package. | Not implemented (and rejected as a slash command) | pi's CHANGELOG describes pi-TUI features that PiDroid reimplements; most entries don't apply. A PiDroid-specific changelog (if added later) would live in `SettingsView`, not as a slash command. See spec §3.3. |
| `/hotkeys` | Renders the keybinding cheatsheet. | Rejected | Assumes a physical keyboard. No mobile equivalent. |
| `/reload` | `handleReloadCommand()`: reloads extensions and skills without restart. | Slash | `routeSlashCommand` returns `reload_extensions` → worker `reload_extensions` RPC (`slash-command-router.ts:70`). The worker handler calls upstream `AgentSession.reload({ beforeSessionStart })` **in place** — same session object, history preserved — exactly the call `handleReloadCommand` makes; the only PiDroid-specific work is making `OPFSResourceLoader.reload()` re-read (it was upstream-shaped but a no-op), re-syncing renderers in `beforeSessionStart`, and re-materializing surfaces from history afterward. Guarded on `currentSession.isIdle` (mid-turn call returns `{status: "busy"}` instead of reloading); per-extension load refusals from the reload are re-emitted as `extension_error` events rather than swallowed. This is the *activation* half of on-device extension authoring — see `docs/architecture/security.md` § "Phase 4 — activation" and spec §11/§17.1 phase 4. |
| `/debug` | `handleDebugCommand()`: dumps the TUI's rendered terminal lines + agent messages to a debug log file. | Not implemented (planned alias) | `DiagnosticsView.tsx` already exists and serves the same intent (bug-report-friendly diagnostic surface). Spec §3.1 (Phase A) proposes a `/debug` slash alias that opens it. PiDroid's diagnostics are not the same as pi's terminal-render dump — they're version strings, recent errors, boot timings, etc. |
| `/resume` | `showSessionSelector()`: pick a session to resume. | Implicit | App boot resumes the most recent session for the current cwd. Explicit selection happens through `SessionsView` (tap a session row → `switch_session` RPC). |
| `/quit` | Calls `shutdown()`. | Rejected | Android handles app lifecycle (back gesture, recent-apps swipe). |
| `/arminsayshi`, `/dementedelves` | pi-TUI easter eggs (visual effects in the terminal). | Rejected | TUI cosmetic. |

---

## Notable Asymmetries

A few command-to-PiDroid mappings are not 1:1 and bear calling out:

- **`/share` is semantically different, and folded into Export.** pi uploads to a GitHub gist via the `gh` CLI. PiDroid delivers the same intent through the **Export** action (`export_session_jsonl`), which hands the exported session to Android's `ACTION_SEND` share sheet — routing to whatever apps the user has installed (Slack, email, Gist app, Drive, ...) — and falls back to a file on desktop. Same intent (move the conversation somewhere else), entirely different mechanism; the `gh` route is not viable on Android. A dedicated `/share` slash command was tried and removed as a redundant duplicate of Export — see [decision 2026-07-19](../superpowers/decisions/2026-07-19-remove-redundant-share-extension.md).
- **`/login` and `/logout` are PiDroid-owned.** pi's TUI `/login` opens an in-terminal selector and runs pi-coding-agent's OAuth flow. PiDroid implements its own OAuth flow end-to-end (`src/oauth/`, `src-tauri/src/oauth_window.rs`) because the TUI flow assumes a CLI/browser pairing that doesn't fit mobile. See `docs/architecture/oauth-flow.md`.
- **`/debug` will be re-purposed.** pi's command dumps terminal rendering state — useless in PiDroid. The proposed PiDroid `/debug` opens the existing `DiagnosticsView` (versions, errors, boot timings, runtime info). Same name, same intent (give me diagnostics for a bug report), different content.
- **Extension-registered commands.** pi extensions can register their own commands; pi's TUI dispatches them through the same handler chain. PiDroid surfaces them via `get_commands` RPC (`src/pi-rpc/types.ts:94`) and pass-through dispatch in `routeSlashCommand` (`src/ui/slash-command-router.ts:86`). This path works identically — any pi extension's slash command works in PiDroid without extra plumbing.

---

## Adding a New Slash Command

When you add a new typed slash command:

1. Add a branch in `routeSlashCommand` (`src/ui/slash-command-router.ts`) returning a `SlashCommandAction`. Extend the `SlashCommandAction` union if no existing action type fits.
2. Handle the new action in `ChatView.tsx` (where existing actions are dispatched).
3. If the command needs new worker functionality, add a Pi RPC command in `src/pi-rpc/types.ts:18-96` and implement it in the worker.
4. Unit-test the router branch in `tests/slash-command-router.test.ts` (the router is pure, no DOM/RPC needed).
5. Playwright/Android coverage only if behavior depends on platform-specific surfaces (clipboard, share intent, file picker).

When considering whether to add one at all, apply the rubric in the spec doc. The default answer is "expose via UI"; slash commands are reserved for cases where typing is faster, the command takes a natural text argument, or there's no good UI home.

---

## References

- Router and dispatch: `src/ui/slash-command-router.ts`, `src/ui/ChatView.tsx`
- Pi RPC command catalogue: `src/pi-rpc/types.ts:18-96`
- pi TUI command source (handler chain): `node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/interactive-mode.js` (lines ~1949–2066)
- pi handler bodies referenced above: `handleShareCommand` (line 4110), `handleCopyCommand` (4197), `handleChangelogCommand` (4263), `handleDebugCommand` (4433), `handleReloadCommand` (3948)
- Forward-looking decisions: `docs/superpowers/specs/2026-05-21-slash-commands.md`
- OAuth divergence: `docs/architecture/oauth-flow.md`
