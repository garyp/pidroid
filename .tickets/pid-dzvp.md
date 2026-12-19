---
id: pid-dzvp
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, core, ui, ux]
---
# List extension commands in the / sheet before the runtime has booted

ExtCommands is per process (core/pidroid-core/src/ui_runs.rs), so after a process start the / sheet lists no extension commands until the agent's modules have loaded (the J58-J60 journey polls up to 30 s), and ConversationPage._commandLabels (ui/lib/conversation/conversation_page.dart:88,147) stays stale until the next report. Slots persist in the store; commands do not. Also from the ledger: a failed ui_commands report is not retried, and _commandLabels is not refreshed when the list changes. Fix idea: persist the command list (or last report) and refresh the labels on change; retry a failed report. Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46). (M8; T9 minors)

