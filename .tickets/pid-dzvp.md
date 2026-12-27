---
id: pid-dzvp
status: in_progress
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, core, ui, ux, release-2-4]
---
# List extension commands in the / sheet before the runtime has booted

**Problem:** after a process start the `/` sheet lists no extension commands until the agent's modules have loaded (the J58-J60 journeys in `docs/testing/user-journeys.md` poll up to 30 s for them). The slash sheet's labels in the conversation page stay stale until the next report.

**Where:**
- `ExtCommands` (`core/pidroid-core/src/ui_runs.rs`, near line 680) is in memory, one list per process, and a new runtime clears it (`ExtCommands::clear`). Slot surfaces persist in the store; commands do not.
- `ConversationPage` reads the labels once (`ui/lib/conversation/conversation_page.dart:144`, `_gateway.commands().then(...)` into `_commandLabels`, used at :88) and never refreshes them when the list changes.
- The runtime reports its list with `ui_commands` from `reportCommands` (`runtime-js/src/pidroid/ui.ts:121-135`). A failed report is not retried by itself: the list goes out again only at the next change to the commands.

**To see it:** install an extension that registers a command, force-stop and reopen the app, open a conversation and type `/` at once: the command is missing until the agent has loaded.

**Fix ideas:** persist the last reported list (or the last report) so the sheet shows it at start; refresh `_commandLabels` when the list changes (a stream like the one `watch_*` functions give); retry a failed `ui_commands` report.

## Acceptance Criteria

After a restart the `/` sheet lists the extension commands without waiting for the runtime; run rows pick up a changed label; a failed report is retried (a test for each).
