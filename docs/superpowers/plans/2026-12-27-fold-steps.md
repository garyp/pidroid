# Fold each run of steps into one line (pid-wqqs)

**Goal:** each run of steps between two pieces of the assistant's text shows as one quiet line that opens to the slim
rows. Requirements and acceptance: ticket pid-wqqs. Mockup: project files, `quiet-conversation/levels.png`.
Owner decision 37.

## Design

### Duration (runtime → Rust → UI, additive)

Only prompts and replies carry a time today. A tool result gets one too, so a run can show how long it took.

- `runtime-js/src/ui-feed.ts`: the `toolResult` feed entry takes `...sentAt(m)`.
- `core/pidroid-core/src/ui/conversation.rs`: `FeedEntry::ToolResult` gets `at_ms` (lenient, like the others); a tool
  item's `at_ms` is its result's (`shown_time`), and a thinking item's is its assistant entry's.
- No stored format changes: the feed is derived from the conversation, and `timestamp` is already stored by pi-ai.

A run's duration is from the `at_ms` of the prompt or reply before it to the latest `at_ms` among its steps. It is
left out when either is missing, or under one second. It includes time spent waiting for the user.

### Grouping (`ui/lib/conversation/step_group.dart`, new, pure)

`groupSteps(rows, ...)` turns the `ChatRow`s of `overlay` into entries: either a single row, or a `StepGroup` of
consecutive steps.

- A **step** is a thinking item, or a tool row (item or slot) that is not content.
- **Content** ends a group and stays as it is: prompts, replies, extension run rows (`RunRow`), `render_ui` surfaces,
  a tool row whose view has components, and a row with an extension proposal card.
- A `codemode` script that drew surfaces is a step, and its surfaces follow the group as content (so the surfaces
  move out of the script row's entry).
- A streaming row: its thinking is a step (the last of the group while the text is empty); its text ends the group.
- A group of one step is shown as its slim row, with no line.
- A group's key is stable while it grows: the key of the row before it (`start` if none).

### The line (`ui/lib/conversation/step_group_line.dart`, new)

- Finished: status icon, `N steps · 8 s`, chevron. With failures: error icon, `N steps · 1 failed`.
- In progress (the last group, the run busy): the current step (the last unfinished one, else the last): its icon and
  name and summary, as its own row says them. These are runtime-reported, so they sit in an `AgentContentFrame`.
- Waiting on an approval: hand icon, `<step> · waiting for you`.
- A failed step is one whose status is `error`, or a script with a failed nested call.

### What stays visible when folded

Under the line, indented with a rule: failed steps and steps with approval cards (row plus cards). Opened, every step
shows in order. Cards are never inside the fold.

### State

The page keeps a set of open group keys (as long as the page is on screen). Rows keep their own expanded state as
they do today.

## Tasks

1. **Times on tool results.** Tests first: `runtime-js/test` (ui-feed: a tool result carries `atMs`), a
   `conversation.rs` test (tool and thinking items carry `at_ms`). Then implement. No bindings regeneration is needed
   (`UiItem.at_ms` exists).
2. **`step_group.dart`.** Tests first in `ui/test/step_group_test.dart`: the grouping rules above, group keys stable as
   steps arrive, counts, failures, duration and its format.
3. **The line and the conversation page.** Widget tests first in `ui/test/conversation_test.dart` (or a new file):
   folded and opened, a row opened inside, in progress, a failure, an approval, one step, text between two groups,
   open state kept across updates. Update existing tests and `ui/integration_test/app_test.dart` that look for tool rows
   that are now folded.
4. **Emulator check** on run.cloud with screenshots for the ticket's acceptance list.
