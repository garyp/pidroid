# Agent questions (pid-qyw0)

The assistant can ask the user a question in the middle of a task, and carry on with the answer. The question waits
across app restarts, holds no process, and is listed in the Inbox (architecture spec §7.6: "approvals, agent
questions").

## What exists

- Extension commands and taps have dialogs: `ctx.ui.select`, `confirm`, `input` and `custom`
  (`runtime-js/src/runs/dialogs.ts`). The run parks on the `pidroid.ui-answer` signal, Rust stores the dialog
  (`core/pidroid-core/src/ui_runs.rs`), the app shows it in place of the composer headed "<extension> asks", one per
  conversation, and the drawer marks that conversation "Waiting for you".
- Tools have no way to ask. Pi Durable lets a tool park on a signal and run again when it arrives (README, "Tools
  that park"). pi-coding-agent's own question example (`examples/extensions/question.ts`) is a tool that calls
  `ctx.ui`.
- The Inbox lists approvals, proposals and notices, not dialogs.

## Approaches

1. **Give tools the dialogs commands already have (chosen).** A public `pidroid:ui` call that any extension's tool can
   use, and an `ask_user` built-in that is nothing but a user of it. Follows the upstream pattern, reuses the storage,
   the composer view and the signal, and obeys owner decision 35.
2. A core `ask_user` tool with its own signal, store and card. Less API to design, but a second question mechanism
   beside the dialogs, and core code where an extension can do the job.
3. The tool ends the turn with choice buttons in its row, and a tap sends a user message. No core change, but nothing
   waits, nothing reaches the Inbox and the model loses its place in the task.

## Design

**Public API.** `pidroid:ui` gains a dialog for tools:

```ts
const q = await ask(surface, { title }, api, context);
if (q.park) return q.park;           // Durable runs execute() again when answered
q.answer;                            // {name, context}, or undefined for a cancel
```

It reads signal `ui-<n>` with `api.readSignal`, numbered in call order as a run's dialogs are, and otherwise has Rust
show the surface for this call. Code before it reruns, as before a run's dialog. The exact shape is for the plan.

**Rust.** `ui_custom_show` accepts a tool call's lease as well as a run's. The dialog is stored, queued, answered and
authorized (`write /ui/surfaces`) the same way, and goes when its call ends (answered, stopped, extension turned off
or replaced). `UiInbox` lists every conversation's waiting dialogs. Stored data from 2.3.0 is migrated.

**`ask_user` built-in.** Arguments: `question`, and optionally `options` (short strings). It shows the question, a
button per option, and always a text field so the user can answer in their own words. The result is the chosen or
typed text, or that the user dismissed the question. It declares no capability and asks for no approval. Its row in
the chat shows the question and the answer.

**Inbox.** Each waiting question is an entry with its conversation's title, answerable there with the same surface,
and it counts in the Inbox badge. Tapping the title opens the conversation. A question asked while the app is in the
background posts a notification that opens it (no answer actions in the notification).

**Not in this change:** multiple questions in one call, multiple selection, timeouts.

## Open product questions

- Is the Inbox answerable in place, or only a link to the conversation? Proposed: in place.
- Is a notification wanted? Proposed: yes, for approvals' reason: the task is stuck until the user answers.
- How is the asker headed? Today every dialog says "<extension> asks", so this one would say "ask-user asks".
  Proposed: an extension may give a display name in its manifest, and `ask_user`'s is "Assistant".

## Back and blank answers

Back leaves a tool's question waiting and navigates as usual, since a question keeps in the Inbox and a stray press
cannot be undone; only its close button dismisses it. An extension run's dialog is still cancelled by Back. Send is
disabled while the field is blank.

## Limits

- The header's asker is an integrity aid, not a boundary (owner decision 13). It names the installed extensions whose
  code ran `ask_user` through `executeTool`, directly or further up, or changed the arguments of a call on that way
  (`runtime-js/src/asked-by.ts`). It does not name one that only asks the model to ask, in a prompt section or a tool
  description: that question reads "Assistant asks". Nor does it name one whose `afterResponse` hook changed the
  model's tool call (pid-8ln2). After a restart, a nested call gated before its caller runs again can miss the caller's
  names (pid-94r6).
- A question's extension turned off or replaced cancels its dialog. A dialog a restore dropped is reported to the model
  as dismissed at the next start.
