# PiDroid v2: a conversation's folder

Status: built, 2026-12-15, builder-checked. Owner requests and answers are dated in place. Tickets: `pid-8msw`,
`pid-rlr3`. The default is a folder per conversation since 2026-12-27 (owner; `pid-xr3w`).

## Why

The tickets prompt line ("A repository you are working on keeps tickets in .tickets/ …",
`runtime-js/src/builtins/tickets/index.ts`) shows once the `git` tool has worked on a folder with `.tickets/`. Two
problems came out of the Phase 7c review:

- **`pid-8msw`:** the record of folders git worked on is one set for the whole runtime, which serves every
  conversation, so the line shows in conversations that never touched a repository. A runtime restart loses it.
- **`pid-rlr3`:** the line's `.tickets/` probe reads the VFS outside a tool call, which Rust allows only when no
  approval is needed.

Owner direction:
- The `git` and `tickets` built-ins stay independent: git knows nothing of tickets (2026-12-15), and tickets does not
  read git's state.
- Rather than give the agent a way to change its directory, start the conversation in the right folder (2026-12-15,
  after comparing Pi Durable, pi-coding-agent and Claude Code; see "Upstream check").
- The tickets line shows when the conversation's folder **has** a `.tickets/` subfolder (2026-12-15).

## Approaches considered

1. **Git notifies listeners after each call, tickets listens.** Fixes both tickets, but couples the two built-ins.
   Refused by the owner.
2. **Tickets watches every tool call's `dir` argument.** Independent of git, but a heuristic over other tools'
   arguments, and the probe after a call may run outside the call's approval.
3. **The agent changes its own directory (a `cd` tool).** Neither upstream offers the model one.
4. **A conversation has a folder, chosen by the user (chosen).** The folder is Pi Durable's per-conversation agent
   `cwd`. Sections derive what they show from it. It is the upstream pattern and the primitive Phase 19's projects
   build on.

## Upstream check

- **Pi Durable** (1.8.0 pinned; 1.10.0 current, no `cwd` changes since 1.8.0 in its CHANGELOG): the `cwd` is part of a
  conversation's agent (`AgentChange.cwd`, `dist/harness/types.d.ts`), set by `createConversation({agent: {cwd}})` and
  changed by `conversation.configure({cwd})`, applying from the next request. `HarnessOptions.env` builds every tool
  call's and section's environment from it, and sections render before every request with `input.env`
  (`PromptInput`). There is no "cwd changed" hook; sections follow a change on their own. Example
  `test/examples/25-coding-agent.ts`: the app switches the directory between turns with `root.configure({cwd})`, and
  adds `section("cwd", input => input.env?.cwd)`. Nothing in Pi Durable gives the model a tool to change it.
- **pi-coding-agent:** the cwd is the process's at launch, fixed for the session (sessions are stored per cwd); bash
  runs each command in it, so a `cd` does not carry over. It loads `AGENTS.md`/`CLAUDE.md` from the cwd and its
  ancestors (`core/resource-loader.ts` `loadProjectContextFiles`) and project skills from `<cwd>/.pi/skills`, and the
  prompt names the cwd (`core/system-prompt.ts`).
- **Claude Code:** the launch directory is the project, fixed for the session; its `CLAUDE.md` and skills load at
  start; more folders can be added (`/add-dir`). The shell's `cd` persists only within the allowed folders. A
  subfolder's `CLAUDE.md` loads when the agent reads files there.

## Design

### The folder

- A conversation's **folder** is its Pi Durable agent `cwd`, a VFS path. A new conversation starts in a folder of its
  own, `/workspace/conversations/<date>-<conversation id>` (`runtime-js/src/conversation-folder.ts`), so
  conversations don't reuse the same space by accident (owner, 2026-12-27). The directory is made at its first use (a
  tool call or a prompt section, so the first send), not at creation, so a conversation nothing is sent to leaves
  none. It is never renamed, and stays until its conversation is deleted (`pid-j4j6`); nothing cleans it up on a timer.
- The path is recorded with the conversation's row in the list (`pidroid.conversations`), so it stays a choice after
  the conversation switches away. A conversation that started in another folder has none.
- The own folder is tidiness, not isolation: `/workspace` is read and written without asking from every
  conversation, and permissions are the same as for `/workspace` itself.
- A fork or a task-owned (subagent) conversation works in its parent's folder, which Pi Durable copies with the agent
  (`dist/harness/agent.js` `createAgent`); a scheduled run is a turn of its own conversation, in its folder.
- Allowed folders: an existing directory (or a missing own folder, which is made at its first use) at or under `/workspace` or `/files`, or under a `/shared/<tree>` the user
  added in Settings → Folders. Not `/inbox`, `/extensions` or `/resources`. Rust checks the path (the VFS path rules
  it already has) and that it is a directory; anything else is `invalid: …`.
- Rust normalizes the path (no trailing slash, no `.` or `..` segments) before storing it, so `/workspace` is one
  spelling. Conversations with no stored `cwd`, and those that started in `/workspace`, run in `/workspace`.
- It is stored by Pi Durable in the conversation's `pi.agent` document (`dist/harness/agent.js` stores `cwd` with the
  model and extensions), so it survives a runtime restart with no PiDroid storage of its own and no schema change.
- Only the user sets it. The model has no tool for it.
- Reads need no new grant: `/workspace` and `/files` reads are allowed by default (`broker::capability::fs_default`),
  and adding a `/shared` tree already grants read on it. Writes keep their defaults (`/files` asks). A section's
  `input.env` is `vfsEnv` (`runtime-js/src/vfs-env.ts`) with no live call, so its reads go through the broker's
  no-call path; with these defaults they are allowed. A user rule that makes a folder ask or deny hides the
  section's line, which is the right outcome; no Rust change is needed.
- A folder that goes away later (deleted, or its `/shared` tree forgotten) is left as it is: the conversation's tools
  report the missing path as they would any other, sections that read it show nothing, and the Folder row shows it
  struck through with "missing" (not built yet: `pid-zb5j`). The user picks another. No silent fallback to
  `/workspace`. Decision D6.
- The own folder is the exception to D6: a restore empties `/workspace`, so the conversation's environment
  (`HarnessOptions.env`, built for each tool call and section, a scheduled run's included) makes it again when it is
  missing. Only a path of the own-folder form is made, whether it is the conversation's own or one the user picked
  (another conversation's).

### Setting it

- **New conversation:** it starts in its own folder, and the user can pick another from the **Folder** row of the
  chat's model sheet (`ui/lib/conversation/model_picker.dart`). A new conversation normally
  opens on the stored default with no sheet, so the row is not in the required picker shown when no model is usable.
  The row shows the own folder by default. Tapping it lists the choices: the conversation's own folder, `/workspace`, the folders
  directly under `/files/repos/` (where the git tool's clones go), the `/shared` trees, and "Other folder…" (a path
  typed under `/workspace` or `/files`, checked by Rust when the user confirms; an invalid one keeps the sheet open
  with Rust's message). A current folder that is none of
  these heads the list. A path too long for its line keeps its end, the part that tells folders apart. The `/shared` trees come from the host's existing `folders()` (`ui/lib/host.dart`, the list
  Settings → Folders shows). Decision D1.
- **An existing conversation:** the same row in the chat's model sheet (opened from the stats line) changes it with
  `configure({cwd})`, from the next request. Pi Durable reads the `cwd` again for each request and each tool call, so
  a change while a run works would reach the turn under way: it is refused while the conversation is busy (`The
  conversation is busy. Try again when it is idle.`).
- Rust API: `new_conversation(agent, folder: Option<String>)` and `set_conversation_folder(conversation_id, folder)`,
  next to `configure_conversation`. The runtime's `createConversation` takes the folder; a new op calls
  `configure({cwd})`. The conversation's folder is reported with its agent (`UiChatAgent` gains `folder`), so the
  chat can show it. It is the stored value: the UI shows a change at once, though a turn already under way finishes
  in the old folder.
- **Shown in the chat:** the stats line shows the folder's last segment when it is neither `/workspace` nor the
  conversation's own folder (e.g. `pidroid · Claude Sonnet 5.5`). Decision D2.

### Sections

- **`working_folder`** (new built-in `working-folder`): one line,
  `Working folder: <cwd>. Relative paths in tools resolve here.`,
  shown only when the folder is not `/workspace` (the existing prompt already describes `/workspace`). Decision D3.
  In a conversation's own folder it goes on: `Other conversations' folders are beside it. Put files to keep or share
  between conversations at the top of /workspace or in /files.`
- **`tickets`:** shows its line when `<input.env.cwd>/.tickets` is a directory, read through `input.env`. No other
  state. `gitFolders()` and its set are removed from the git built-in.
- Both are per conversation and survive a restart: the `cwd` is stored in the conversation.

### The clone flow

The agent clones `https://github.com/garyp/pidroid` into `/files/repos/pidroid` in a conversation. The
user then starts a new conversation in that folder (or switches this one) from the Folder row. The git tool's clone
result says nothing about folders (git stays independent); the model can suggest the switch in its answer. An app
offer ("Continue in this folder") after a clone would need the app to watch git, so it is left out. Decision D4.

## Phase 19 (Projects)

Phase 19 (`pid-vys6`) groups conversations into projects with shared instructions, context and attachments;
`pid-xnk7` says a project should name the repositories its conversations work on. This design is the primitive that
builds on: a project would have a folder, and a conversation started in the project starts in it. The project's
instructions, and later the folder's own `AGENTS.md` and `.agents/skills` (as pi-coding-agent and Claude Code load
them), would come from that folder. Nothing here decides how projects are stored or shown; Phase 19's own brainstorm
does. Linking `pid-vys6` and `pid-xnk7` to this work.

## Decisions (made by the controller; for the owner to check)

- **D1:** The picker lists `/files/repos/*` because that is where clones go (Phase 7b design); other folders are typed.
  A full folder browser waits for Phase 19 or a need.
- **D2:** The folder shows in the stats line only when it is not the default, to keep the common case unchanged.
- **D3:** A `cwd` section is added because relative paths in tools now resolve to a folder the model would otherwise
  not know. None for `/workspace`.
- **D4:** No automatic offer to switch after a clone; the user switches.
- **D5:** A conversation's folder does not change its attachments' place (`/inbox/attachments/<conversation id>/`).
- **D6:** A folder that disappears stays set and is shown as missing; nothing falls back silently.

## Testing

- runtime-js: the tickets section shows for a conversation whose `cwd` has `.tickets/` and not for one whose `cwd`
  lacks it (two conversations, one runtime); the `cwd` section's line; `createConversation` with a folder; configuring
  the folder.
- Rust: folder validation (each mount, a file, a missing path, `..`); `new_conversation` and
  `set_conversation_folder` reach the runtime; `tests/tickets_tool.rs` starts its conversation in the clone and checks
  the section, without a folder grant.
- Flutter: the Folder row in the picker (default, choosing, typed path refused when invalid); the stats line.
- Emulator: one journey that starts a conversation in a folder with `.tickets/` and checks the model sees the line
  (the mock's probe).
