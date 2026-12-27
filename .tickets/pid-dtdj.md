---
id: pid-dtdj
status: in_progress
deps: []
links: []
created: 2026-12-27T11:22:18Z
type: bug
priority: 1
parent: pid-tg2e
tags: [ui, ux, release-2-4, owner-observations]
---
# Show a script's nested tool calls as slim rows

Owner observation on the published 2.3.0 (2026-12-27): "the tool calls are now slimmer looking, but tool calls within a codemode script still take up a lot of space and don't look as nice as the direct tool calls." The nested calls are drawn by codemode's tool view (runtime-js/src/builtins/codemode/package.json: a List of Columns of name, status and args Text), not by the compact rows of pid-7zpp (ui/lib/conversation/compact_row.dart, tool_row.dart). Reuse that design rather than making a second one (screenshots: the project files under pid-7zpp/).

## Acceptance Criteria

A script's nested calls show as slim lines that look like direct tool calls: status icon, name and one-line argument summary, with running and failed visible without expanding and all of each call's arguments reachable. Checked on a run.cloud emulator and accepted by product review.

