# Fold each run of steps into one line (pid-wqqs)

**Goal:** each run of steps between two pieces of the assistant's text shows as one quiet line that opens to the slim
rows. Requirements and acceptance: ticket pid-wqqs. Mockup: project files, `quiet-conversation/levels.png`.
Owner decision 37.

## Design

### Grouping (`ui/lib/conversation/step_group.dart`, new, pure)

`groupSteps(rows, ...)` turns the `ChatRow`s of `overlay` into entries: either a single row, or a `StepGroup` of
consecutive steps.

- A **step** is a thinking item, or a tool row (item or slot) that is not content.
- **Content** ends a group and stays as it is: prompts, replies, extension run rows (`RunRow`), `render_ui` surfaces,
  a tool row whose details say `_keepVisible: true` (any tool's; `ask_user`
  sets it on an answered question), and a row with an extension proposal card.
- A `codemode` script that drew surfaces is a step, and its surfaces follow the group as content (so the surfaces
  move out of the script row's entry).
- A streaming row: its thinking is a step (the last of the group while the text is empty); its text ends the group.
- A group of one step is shown as its slim row, with no line.
- A group's key is stable while it grows: the key of the row before it (`start` if none).

### The line (`ui/lib/conversation/step_group_line.dart`, new)

- Finished: status icon, `N steps`, chevron. With failures: error icon, `N steps · 1 failed`.
- In progress (the last group, the run busy): the current step (the last unfinished one, else the last): its icon and
  name and summary, as its own row says them. These are runtime-reported, so they sit in an `AgentContentFrame`.
- Waiting on an approval, or on a tool's question while the run is in progress: hand icon, `N steps · waiting for you`,
  with `· M failed` if any failed.
- The step row whose question is up (a lone row, or in an opened run) reads `Waiting for you`, as with an approval: the
  dialog's `runId` is the asking call's task id (`ext_runs.task_id`), matched against the slot's `taskId` and
  `nestedTaskIds`.
- A failed step is one whose status is `error`, or a script with a failed nested call.

### What stays visible when folded

Under the line, indented with a rule: failed steps and steps with approval cards (row plus cards). A cut notice
(`N bytes not shown`) needs nothing from the user, so it folds with its step. Opened, every step shows in order. Cards
are never inside the fold.

### State

The page keeps the row keys of the steps in the open groups (as long as the page is on screen): a group is open if
any of its steps is among them, so it stays open as earlier steps load and as live steps turn into held ones. Rows keep their own expanded state as
they do today: the line and each row under it
are entries of the feed list, keyed by the row, so a row keeps its state as its run splits or earlier items load, and
only the rows near the screen are built. Streamed thinking lands under another key, so an open run is carried over to
the item it lands as. Opening or closing a run keeps its line where it was on screen: the page measures the line after
the change and scrolls back by what it moved.

## No duration

The line says no duration: a run's time would count the time spent waiting for the user, and nothing the feed holds
says that a run waited. Waits come from the approval gate, from approvals asked by a running tool's host calls and
from tool questions (`pidroid:ui` `ask`), for direct and nested calls; recording them would mean new persisted state.

## Tasks

1. **`step_group.dart`.** Tests first in `ui/test/step_group_test.dart`: the grouping rules above, group keys stable as
   steps arrive, counts and failures.
2. **The line and the conversation page.** Widget tests first in `ui/test/conversation_test.dart` (or a new file):
   folded and opened, a row opened inside, in progress, a failure, an approval, one step, text between two groups,
   open state kept across updates. Update existing tests and `ui/integration_test/app_test.dart` that look for tool rows
   that are now folded.
3. **Emulator check** on run.cloud with screenshots for the ticket's acceptance list.
