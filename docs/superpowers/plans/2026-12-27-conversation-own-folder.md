# A Folder per New Conversation: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** A new conversation starts in its own folder, `/workspace/conversations/<date>-<conversation id>`.

**Architecture:** Only the default of the conversation's existing folder (Pi Durable's agent `cwd`) changes. The
runtime's `createConversation`, which both Rust's `new_conversation` and boot use, names the folder in the creating
commit and records it in the conversation's list row. The environment builder, which Pi Durable runs for every tool
call and section, makes it when it is missing, the first use included. No host function is added.

**Tech Stack:** runtime-js (TypeScript, Pi Durable 1.12.0), pidroid-core (Rust), Flutter.

**Spec:** ticket `pid-xr3w`; `docs/superpowers/specs/2026-12-15-pidroid-v2-conversation-folder-design.md`.

## Global Constraints

- Conversations that exist keep `/workspace`; no migration. No timed clean-up.
- Only a path of the own-folder form is made again, a picked one of that form included; any other missing folder the
  user picked stays missing (D6).
- Approvals and lasting permissions are unchanged. The folder is tidiness, not isolation, and copy says so.

## Upstream check (Pi Durable 1.12.0)

- `ConversationCreateOptions.init` runs in the creating commit with the new id, after `agent` is applied, and
  `configure(tx, id, {cwd})` is exported (`dist/harness/types.d.ts`, `dist/index.d.ts`): the id can be in the name.
- `HarnessOptions.env` "builds a conversation's environment at each use … may be async" (`dist/harness/types.d.ts`).
- A fork keeps its parent's `pi.agent`, and a task-owned conversation copies its owner's (`dist/harness/agent.js`,
  `createAgent`), so both work in the parent's folder with no PiDroid code.

## Decisions

- **Who creates it:** the runtime, through `vfs_mkdir`, not `App::new_conversation`. Boot creates a conversation the
  user sees without going through Rust's function, and only the runtime knows the id while creating.
- **It is made at first use, not at creation,** so unused New conversation taps leave no empty folders. A conversation
  with messages but no files still has an empty one.
- **The short id is the conversation's id.** The app can tell a conversation's own folder from another's (for the
  stats line, and later for deleting it, `pid-j4j6`) with nothing stored. The date is the phone's local one.
- **When it is made:** at each use (a tool call or a prompt section), which covers scheduled runs that fire with
  no UI and a folder deleted while the app runs. Opening a conversation reads nothing from it, so needs no step.
- **A fork's stats line** shows the folder, since it is its parent's.
- **The Folder dialog** offers the conversation's own folder first, from the path recorded in its row
  (`folder_choices(conversation_id)`), so it stays a choice after a switch away. A path too long for its line keeps
  its end: Flutter's `TextOverflow` only cuts the end, so the line measures the text itself.
- **The ticket closes in the PR** (tickets skill: close in the commit that finishes it).

## Review Focus

- A restore empties `/workspace`, then a tool call lists `.`: it finds an empty folder, not an error (Task 1).
  Scheduled runs have no test of their own here; they are checked on an emulator.
- A folder the user picked under `/workspace`, not of the own-folder form, goes missing: it stays missing (Task 1).
- Two conversations write the same relative name: two files (Task 1).
- The user picks the own folder again after it was deleted: accepted (Task 1).
- The stats line of a conversation working in another conversation's folder shows it (Task 2).

### Task 1: The folder, in the runtime

**Files:** create `runtime-js/src/conversation-folder.ts`, `runtime-js/test/conversation-folder.test.mjs`; modify
`runtime-js/src/harness-adapter.ts`, `runtime-js/src/builtins/working-folder/index.ts` and its test; test
`core/pidroid-core/tests/conversations.rs`.

**Interfaces:** `conversationFolder(date: string, id: string): string`; `isConversationFolder(path: string): boolean`;
`ensureConversationFolder(folder: string): Promise<void>`;
`conversationEnv(target: {cwd?: string | null}, context: Context): Promise<VfsExecutionEnv>`.

- [ ] Failing unit tests: the name, which paths count, a missing own folder is made, a missing picked one is not.
- [ ] Failing Rust tests: the boot-created and a new conversation each have an own folder on disk; a relative write
  lands in it; the folder is made again for a tool call after it is removed; a picked one is not; a fork has its
  parent's folder; no approval is asked and no grant is added.
- [ ] Implement; the prompt line for an own folder is: `Working folder: <cwd>. Relative paths in tools resolve here.
  Other conversations' folders are beside it. Put files to keep or share between conversations at the top of
  /workspace or in /files.`
- [ ] Run both suites; commit.

### Task 2: The app

**Files:** `ui/lib/app_catalog.dart`, `ui/lib/conversation/ui_slots.dart`, `ui/lib/conversation/model_picker.dart`;
tests `ui/test/ui_slots_test.dart`, `ui/test/model_picker_test.dart`.

**Interfaces:** `appData(agent, {required String conversationId, required bool busy, required bool loaded})`.

- [ ] Failing tests: `folderName` and `folderPrefix` are empty for the conversation's own folder and set for another
  conversation's; the Folder row shows the own folder; the dialog lists it checked, with `/workspace` offered.
- [ ] Implement; run the affected tests; commit.

### Task 3: Docs and journeys

**Files:** the spec, `docs/release/known-limits.md`, `runtime-js/agent-docs/README.md`,
`runtime-js/agent-docs/docs/extension-ui.md`, doc comments in `core/pidroid-core/src/ui` (and their generated Dart
copies), `ui/integration_test/app_test.dart` where a journey assumes `/workspace`.

- [ ] Update; run `scripts/pr-checks.sh`; commit; push.
