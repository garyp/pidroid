# A conversation's folder: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each conversation has a user-chosen folder (Pi Durable's agent `cwd`); the tickets prompt line shows when
that folder has `.tickets/`, with no link between the `git` and `tickets` built-ins.

**Architecture:** The runtime creates and configures conversations with a `cwd` and reports it in the feed's agent.
Rust checks the folder's path and mount, exposes it to the UI, and passes it through. Sections read `input.env.cwd`.
The UI picks the folder in the model sheet and shows it in the stats line.

**Tech Stack:** TypeScript on Pi Durable 1.8.0 (runtime-js), Rust (pidroid-core, flutter_rust_bridge 2.13.0), Flutter.

**Spec:** `docs/superpowers/specs/2026-12-15-pidroid-v2-conversation-folder-design.md`

## Global Constraints

- The default folder is `/workspace`; a conversation with no stored `cwd` runs there.
- Allowed folders: a directory at or under `/workspace` or `/files`, or at or under `/shared/<tree>`. Not `/inbox`,
  `/extensions`, `/resources`, `/`, or `/shared` itself.
- Folders are normalized (`broker::path::normalize_vfs`): no trailing slash, no `.`/`..`.
- Only the user sets the folder; no model-facing tool.
- `git` knows nothing of tickets; `tickets` reads nothing of git's. `gitFolders()` is removed.
- The tickets line, exactly as today: `A repository you are working on keeps tickets in .tickets/: use ticket_list,
  ticket_show and ticket_write, and read its .agents/skills/tickets/SKILL.md first if it has one.`
- The `working_folder` section, one line: `Working folder: <cwd>. Relative paths in tools resolve here.`; none for
  `/workspace`.
- No migration code (CLAUDE.md "Pre-release data policy"); `cwd` lives in Pi Durable's `pi.agent`.
- Code comments describe the code as it is (CLAUDE.md "Code comments").

## Review Focus

1. A folder with a trailing slash or `..` (`/files/repos/x/`, `/files/a/../b`) is stored normalized, so the
   `working_folder` section does not show for `/workspace/`.
2. A folder that does not exist, or is a file, is refused when set (`invalid: <path> is not a folder`), not stored.
3. Two conversations in one runtime: only the one whose folder has `.tickets/` shows the line.
4. The runtime reports a `cwd` Rust did not set (a hostile or stale value): Rust shows it only if it passes the same
   check, else the chat shows no folder.
5. A folder deleted after it was set: sections show nothing, nothing throws, the stats line still shows the folder.

---

### Task 1: Runtime: folder on create and configure, the feed, the sections

**Files:**
- Modify: `runtime-js/src/harness-adapter.ts` (`createConversation`, new `setConversationFolder`, `installBuiltin`)
- Modify: `runtime-js/src/entry.ts` (export `setConversationFolder`)
- Modify: `runtime-js/src/ui-feed.ts` (`FeedAgent.folder`, `shapeAgent`)
- Create: `runtime-js/src/builtins/working-folder/index.ts`, `package.json` (`{"name":"working-folder",...}`)
- Modify: `runtime-js/src/builtins/tickets/index.ts` (`render` from `input.env`)
- Modify: `runtime-js/src/builtins/git/index.ts` (remove `worked`, `gitFolders`)
- Test: `runtime-js/test/tickets.test.mjs`, `runtime-js/test/ui-feed.test.mjs` (or where `shapeAgent` is tested),
  a new `runtime-js/test/working-folder.test.mjs`

**Interfaces:**
- Produces: `createConversation(agent?: AgentChoice | null, folder?: string | null): Promise<string>`;
  `setConversationFolder(id: string, folder: string): Promise<void>`; `FeedAgent.folder?: string` (the stored `cwd`,
  omitted when none is stored).
- Both functions check `folder` with the VFS: `fileInfo` kind `directory`, else throw
  `invalid: <folder> is not a folder`. Rust has already checked the path's form and mount.

- [ ] Tests first: `tickets.test.mjs` `the_prompt_section_shows_for_a_conversation_whose_folder_has_tickets` replaces
  the git-based test: render with `{ env: new VfsExecutionEnv("/files/tracked") }` (has `.tickets/`) returns the line;
  with `/files/plain` (no `.tickets/`) and with a missing folder returns `undefined`; render never calls git.
  `working-folder.test.mjs`: `/files/repos/x` gives exactly the line above; `/workspace` and no env give `undefined`.
  Feed: `shapeAgent` with `pi.agent.cwd: "/files/repos/x"` has `folder: "/files/repos/x"`; without `cwd`, no `folder`.
- [ ] Implement; `git.test.mjs` still passes with `gitFolders` gone.
- [ ] `npm test` and `npm run typecheck` pass; commit.

### Task 2: Rust: the folder check, the agent calls, the UI API

**Files:**
- Modify: `core/pidroid-core/src/models.rs` (new `check_folder`)
- Modify: `core/pidroid-core/src/agent.rs` (`new_conversation` takes `folder`, new `set_conversation_folder`)
- Modify: `core/pidroid-core/src/ui/app.rs`, `core/pidroid-core/src/ui/api/mod.rs`, `ui/api/types.rs`
  (`UiChatAgent.folder: Option<String>`), `core/pidroid-core/src/ui/conversation.rs` (`agent_from`)
- Regenerate: `flutter_rust_bridge_codegen generate` (from `ui/`)
- Test: unit tests in `models.rs` and `ui/conversation.rs`; `core/pidroid-core/tests/tickets_tool.rs`

**Interfaces:**
- Produces: `pub fn check_folder(folder: &str) -> Result<String, String>` (normalized path, or the reason);
  `ui::api::new_conversation(agent: Option<UiAgentChoice>, folder: Option<String>)`;
  `ui::api::set_conversation_folder(conversation_id: String, folder: String) -> Result<(), UiError>`
  (`invalid: …` for a refused folder); `UiChatAgent.folder: Option<String>` (`None` for none stored, `/workspace`,
  or a value `check_folder` refuses).
- Runtime calls: `createConversation [choice, folder|null]`, `setConversationFolder [id, folder]`.

- [ ] Tests first: `check_folder` accepts `/workspace`, `/workspace/a`, `/files/repos/x/` (→ `/files/repos/x`),
  `/files/a/../b` (→ `/files/b`), `/shared/t`, `/shared/t/a`; refuses `/`, `/shared`, `/inbox/a`, `/extensions`,
  `/resources/x`, `relative`, `/files/../..`, a control character. `agent_from` keeps a valid folder, drops
  `/workspace`, drops `/inbox/x`. `tickets_tool.rs`: after the clone, `set_conversation_folder` to the clone; the
  next request carries the section; the test no longer grants the folder (`grant(... /files ...)` for reads removed
  where only the section needed it).
- [ ] Implement; regenerate the bindings; fix callers of `new_conversation` (Dart: `folder` named, default null).
- [ ] Focused `cargo nextest` (`models`, `ui::conversation`, `tickets_tool`, `git_tool`, `models` test target) and
  `cargo clippy` pass; commit.

### Task 3: Flutter: the Folder row and the stats line

**Files:**
- Modify: `core/pidroid-core/src/ui/api/mod.rs` (new `folder_choices() -> Result<Vec<String>, UiError>`:
  `/workspace` then the directories directly under `/files/repos`, sorted)
- Modify: `ui/lib/gateway/gateway.dart`, `rust_gateway.dart` (`newConversation(agent, folder)`,
  `setConversationFolder`, `folderChoices`), test fakes
- Modify: `ui/lib/conversation/model_picker.dart` (Folder row in the sheet; `ChatStatsLine` shows the folder's last
  segment and ` · ` before the model when `agent.folder` is set)
- Test: `ui/test/model_picker_test.dart`

**Interfaces:**
- Consumes: Task 2's API. `/shared/<name>` choices come from `Host.folders()`.
- The row reads `Folder` with the path as subtitle; tapping opens a list: the choices, then `Other folder…` (a text
  field; Rust's `invalid: …` message shows under it and the dialog stays open). For a new conversation the pick
  goes to `newConversation`; for an open one, `setConversationFolder` at once.

- [ ] Widget tests first: the row shows `/workspace` by default; picking `/files/repos/pidroid` for a new
  conversation passes it to `newConversation`; picking for an open conversation calls `setConversationFolder`; a
  refused typed path shows the message and keeps the dialog; the stats line shows `pidroid · <model>` when the folder
  is `/files/repos/pidroid` and only the model when it is null.
- [ ] Implement; `flutter analyze` clean; the model picker and chat tests pass; commit.

### Task 4: Close out

- [ ] `pid-8msw`, `pid-rlr3` closed in the last commit; the design's status line notes it is built.
- [ ] Phase-end checks scaled to the change: full `npm test`; Rust targets touched; Flutter tests; one emulator run
  of the journeys that create conversations or use the model sheet (`UI_ONLY=set_key_boots,approval_inline_allow_once,render_ui_inline_and_pin,home_action_starts_turn,new_conversation_isolated,model_picker_reaches_model,attachments_pick_and_send`)
  since `newConversation`'s signature changed. No new journey: the Rust test covers the section end to end, and
  widget tests cover the row (ruling: lean on-device tests, owner 2026-12-04 cadence).
- [ ] Final review of the branch on the most capable model; fix wave; PR when the owner asks.
