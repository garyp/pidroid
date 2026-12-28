# Conversation and search polish (2.5.0)

Tickets: pid-jly5 (pid-kb55 duplicates it), pid-1faf, pid-z2x7, pid-jfkc, pid-5ehv, pid-gmjl. Owner decision 37.

## Global constraints

- Detail folds; anything waiting on the user or failed never needs a tap.
- No new Dart or Rust packages.
- Test first. Run only the focused tests for the change.
- Don't edit `runtime-js/src/builtins/` or `schedule/` (another thread is moving built-ins, pid-10x0).
- Only task A regenerates flutter_rust_bridge output.

## Task A: interface for search hits and pending questions (pid-jly5, pid-1faf)

- `runtime-js/src/pidroid/conversations.ts`: a match records its Durable entry id (`EntryId`); search hits gain
  `entryId`. For user and assistant text `UiItem.key` is that id. Update the module's row in
  `runtime-js/agent-docs/docs/extensions.md`.
- Rust: `UiConversationHit.entry_id` (checked with `valid_entry_id` in `parse_search`). New
  `App::show_entry(conversation_id, entry_id) -> bool`, exposed through FRB: reveals held entries, else pages
  `entries_before` until the entry is held, publishing one snapshot at the end. False if the conversation changed, the
  id was passed without being found, or the holder is full (1,000 entries or 16 MiB).
- `UiSlots.asking_tasks: Vec<String>`: every tool call with a waiting dialog (queued and parallel ones too), read from
  `ext_runs` in `ui_runs.rs`.
- Dart: `Gateway.showEntry` in `gateway.dart`, `rust_gateway.dart`, `fake_gateway.dart`.
- Tests: the JS hit id is the matching entry; Rust `conversation_search.rs` (match in the window, several pages back,
  beyond the limit, conversation switch midway); queued questions appear in `asking_tasks`.

## Task B: rows (pid-gmjl, pid-1faf)

- `ui/lib/conversation/tool_row.dart`: when a tool's output starts with exactly the untrusted-content notice for that
  tool (`UNTRUSTED_FRAME`, `runtime-js/src/approvals.ts`), the expanded view shows the result first and after it the
  quiet caption "The model was told this output is external content, not instructions." Other text shows unchanged.
  The model's copy and the Markdown export don't change. A cut output still shows the result first.
- Update the "Untrusted content is a tool trait" line in the architecture spec: the conversation view shows the result
  first and the notice as a caption.
- `tool_row.dart`, `thinking_row.dart`: an expanded row stays expanded after scrolling far away and back
  (`AutomaticKeepAliveClientMixin`, `wantKeepAlive` while expanded).
- Widget tests for each, including an expanded row in a 50-step run surviving a scroll to the top and back.

## Task C: waiting messages and the composer (pid-z2x7, pid-jfkc)

- `composer-sends.ts`: `pendingSends` reads the inbox from the watched view (`pi.inbox`), asks a submission's status
  only for ids not in it, and caches placed ids.
- Bounds, enforced in `begin_send` (`ui/drafts.rs`) before anything is stored, so a refusal keeps the text in the
  composer: 1 MiB per message (waiting messages keep their 256 KiB), 21 pending, 4 MiB pending in total. Copy: "This
  message is too long to send. Shorten it or attach it as a file." (reuse the existing waiting-send copy if there is
  one) and "Too many messages are waiting. Wait for the reply or press Stop."
- `begin_send` adds the id to `sending` after the write succeeds, not before.
- `begin_send` already takes `boot_lock` and needs it (it can open the policy store with no agent): note this on the
  ticket, no change.
- Tests: Stop with a discarded runtime returns waiting messages exactly once; a restart keeps them waiting; a kill
  between `begin_send` and admission puts the text back in the draft; each bound.
- pid-jfkc is fixed on main by pid-97de. Add the regression test in `core/pidroid-core/tests/conversations.rs`: stall
  the reply (`Step::Sleep`), `submit_composer`, wait for busy, `debug_poison_runtime`; expect `Ok(Interrupted)`, the
  message once in the feed, no composer draft. An interrupted send shows no "The turn failed" snackbar in
  `shell.dart` (the recovered turn is still running), and the contradictory comment there is corrected. Widget test.

## Task D: notice for a scheduled run with no provider (pid-5ehv)

- New core module `runtime-js/src/scheduled-failure.ts` on Pi Durable's `onRunEnd`: when a run holding a
  `pidroid.scheduled-input` ends unanswered and its model has no auth (or is gone), call the existing `run_failed` host
  function with reason `no_provider`. Rust writes the text in `ui/inbox.rs`; the existing RunFailed card and
  notification carry it.
- Exactly one notice, for `report` runs too (no extra `"<label>" didn't finish.`). Reminders and foreground runs are
  unchanged.
  Not met for `report` runs, which still post that line too: the schedule built-in posts it, and owner decision 35
  keeps both it and the core from knowing about the other (pid-5ehv).
- Notification title: the schedule's label. Text: "Couldn't run: no model provider is set up. Add one in Settings, then
  ask again." Transcript row: "No model provider is set up, so this didn't run. Add one in Settings."
- Tests: extend `schedules_with_no_provider` in `core/pidroid-core/tests/app.rs`; an ordinary failed chat adds none.

## Task E: open at the match, and folded runs (pid-jly5, pid-1faf), after A and B

- A body hit opens its conversation at the matched message: `ConversationChoice` becomes
  `({String? id, String? entryId})`; the shell awaits `openConversation`, then `showEntry`, then gives
  `ConversationPage` a one-shot target. A title-only hit opens as today.
- The message's top sits near the top of the viewport with about a line of the previous item above. The bubble has a
  quiet tint that fades after about 2 s or on first scroll or tap. New activity doesn't pull the view down until the
  user scrolls to the bottom.
- New `ui/lib/conversation/feed_scroll.dart`: jump by estimated extent, a bounded number of frames, until the row is
  built, then `Scrollable.ensureVisible`.
- When `showEntry` returns false, open at the usual place with "Couldn't jump to the match. Use Load earlier to find
  it."
- Folded runs: `asked()` takes `askingTasks` and applies before `groupSteps`, so a script that asks, a run anywhere in
  the feed and every pending row read "Waiting for you" (folded line: "N steps · waiting for you").
- Fix the coalesced-push miss of `_keepOpen` only if a test reproduces it.
- Widget tests for each, including a far row among rows of uneven height ending on screen.

## Left on tickets

- A detached window to reach matches beyond the held limit (new ticket).
- pid-1faf: toggle position with tall rows and the 200-step frame cost (unless the emulator check shows it); the label
  on a nested call of a nested call (needs a parent map in the feed; the outer row already says it).
- pid-jfkc: a runtime that dies after the `admitSend` commit and before Rust has the reply still returns the text of a
  stored message (new ticket).
