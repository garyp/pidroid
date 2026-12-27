# Agent questions implementation plan (pid-qyw0)

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use checkboxes.

**Goal:** The assistant can ask the user a question, wait across restarts, and carry on with the answer.
**Spec:** `docs/superpowers/specs/2026-12-27-agent-questions-design.md`
**Architecture:** A tool-side entry to the existing run dialogs, an `ask_user` built-in on top, and the dialogs listed
in the Inbox and notified.
**Status:** Approved by the Software architect (2026-12-27).

## Global constraints

- Product (Product manager, 2026-12-27): answerable in the Inbox; a background notification that opens the
  conversation; headed "Assistant asks"; never looks like an approval card (no lock badge, no "PiDroid asks", no
  Allow/Deny wording, framed as agent content); Cancel is always there and Stop still works. No multi-select, several
  questions at once or timeouts.
- `ask_user` uses only public extension APIs (owner decision 35).
- No `policy.db` schema change: a tool call's dialog is an `ext_runs` row. Whether a row is a run or a tool call is a
  typed value on `RunRecord`, decided in one place. An empty `token_hash` never matches a lookup.
- The Inbox and the notification work for any waiting dialog and name its asker; nothing is worded for `ask_user`.

## Review focus

1. The app is killed while a question waits: the question is still there and its answer reaches the call (the boot
   sweep in `agent.rs` must not treat a tool call's row as an ended run).
2. Stop while a question waits: the dialog, the Inbox entry and the notification go.
3. Answered twice (Inbox and composer): the second is refused with `NOT_SHOWING`.
4. A question queued behind another in one conversation: the Inbox shows only the one that can be answered.
5. A codemode script calls `ask_user`: it parks and resumes like any call.

### Task 1: a tool can show a dialog (Rust)

**Files:** `core/pidroid-core/src/ui_runs.rs`, `agent.rs` (boot sweep), tests beside them.
**Produces:** `ui_custom_show` accepts a live tool call's lease. `RunRoutes::show_input` gets the call's
`RunRecord` and inserts the row (`token_hash = ''`) when there is none. `stored_runs()` returns runs only. Showing
the same call and number again returns the stored dialog (a safe tool's rerun).

- [ ] Tests: a tool lease shows a dialog that `read_custom_input` returns with the tool owner's extension; the row
      goes with `cancel_task`; the boot sweep keeps it; an unknown lease is still `BadHandle`;
      a second show of one call and number keeps one dialog in its place; `bind` never matches a tool call's row.
- [ ] Implement, run `cargo nextest run -p pidroid-core ui_runs`, commit.

### Task 2: `ask` in `pidroid:ui`

**Files:** `runtime-js/src/pidroid/ui.ts`, `modules.d.ts`, `runs/dialogs.ts` (share the signal and key), `build-config.json`,
`agent-docs/docs/extension-ui.md` (also: never pass model-written components to `ask`, since dialogs get the
`pidroid-app` catalog), `runtime-js/test/`.
**Produces:** `ask(surface, {title?}, api, context): Promise<{park: ToolPark} | {answer: CustomAnswer | undefined}>`;
one dialog per call in this first shape is enough for `ask_user`, numbered `ui-1`.

- [ ] Test (mock model, real runtime): a fixture tool parks, the answer arrives, `execute` runs again and returns it;
      a cancel returns `undefined`.
- [ ] Implement, test, commit.

### Task 3: the `ask_user` built-in

**Files:** `runtime-js/src/builtins/ask-user/{index.ts,package.json}`, `builtins/install.ts`, `build-config.json`
(`publicBuiltins`, so the build refuses a private import).
**Produces:** tool `ask_user({question: string, options?: string[]})`, `replay: "safe"` (a woken call cut off by a restart must not lose the answer), no capability. Surface:
the question, a button per option, a text field and Send. Result text: the answer, or
"The user dismissed the question." Tool view "Question" with `{args.question}`.

- [ ] Tests: each of option, typed text, empty text refused, cancel.
- [ ] Implement, test, commit.

### Task 4: "Assistant asks"

**Files:** built-in manifest (`pidroid.askerName`), the Rust tool owner lookup, `UiCustomInput` (new field `asker`),
`ui/lib/conversation/ui_slots.dart`.
**Produces:** a built-in may name who asks, read by Rust from its shipped manifest, not from anything the runtime reports; an installed extension's `askerName` is ignored, so none can pose as the
assistant.

- [ ] Tests: built-in shows "Assistant asks"; an installed extension declaring it still shows its own name.
- [ ] Implement, test, commit.

### Task 5: questions in the Inbox

**Files:** `ui_runs.rs` (`read_waiting_inputs`: the shown dialog of every conversation), `ui/api/types.rs`
(`UiInbox.questions: Vec<UiCustomInput>` with its conversation id and time), `ui/app.rs` (inbox watch also ticks on
`subscribe_inputs`), `ui/lib/inbox/inbox_page.dart`, `inbox_waiting.dart`, regenerated bindings.

- [ ] Tests: Rust lists one per conversation; widget test shows the entry, answers it, and counts it in the badge.
- [ ] Implement, test, commit.

### Task 6: the notification

**Files:** `core/pidroid-core/src/jni/bridge.rs`, `ui/app.rs` (`Platform::questions`), `HostBridge.kt`, new
`notify/QuestionNotifier.kt` (channel `questions`, title "<asker> has a question", tap opens the conversation,
no actions), Robolectric test.

- [ ] Tests: posted only in the background, cancelled when the question goes, tap intent carries the conversation id.
- [ ] Implement, test, commit.

### Task 7: check and ship

- [ ] `scripts/pr-checks.sh`; emulator run of the Product manager's list (choices, free text, from the Inbox, across a
      restart, cancel, notification, scheduled run, beside an approval card), screenshots to
      `/mnt/project-files/pid-qyw0/`.
- [ ] Code review, fix, close the ticket, PR (merge waits for the coordinator).
