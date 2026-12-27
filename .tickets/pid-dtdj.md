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


## Notes

**2026-12-27T11:29:37Z**

Product requirements (product manager, 2026-12-27). The aim is that all tool activity in a conversation reads as one kind of thing: one slim line per action, the same whether the assistant called the tool directly or from a script.

1. A script stays one slim row, as today: status icon, 'Run script', the count of its calls, and a status word only when it is not plain success. When any nested call failed, the row says so without expanding (for example '3 tool calls, 1 failed').
2. Each nested call is one slim row drawn like a direct call (compact rows of pid-7zpp): status icon, the tool's display name and icon ('Write file', not 'write'), and the one-line argument summary on the same line. No 'ok' text, no second line for the path. Nested rows are indented or grouped under their script so it is clear they belong to it.
3. Status reads the same as for direct calls: running, waiting for approval, failed and denied are visible without expanding; success is only the icon.
4. Tapping a nested row opens its full arguments and result, as tapping a direct row does.
5. While a script runs, its nested rows show as they happen. Once it has finished without a failure, the script collapses to its one row; the user expands it to see the calls. A script with a failed or denied call stays open at that call.
6. A long script must not flood the conversation: show a limited number of nested rows (about ten) with a line to show the rest.
7. Approval cards raised by a nested call are unchanged: full cards, never slimmed.
8. The same look must be available to any extension that shows nested tool calls, not only code mode, without the app knowing code mode by name (owner decision 35). How is the architect's call.

Accepted by product on emulator screenshots of: a finished script collapsed and expanded, a running script, a script with a failed call, one nested row opened, and a script next to direct calls in the same conversation.

**2026-12-27T13:07:54Z**

Implemented on claude/project-thread-uq964f (architect's design): nested rows drawn natively from details.calls (spec 7.6 'A tool's own calls'); not yet reviewed by product, so still open. Where it differs from the product note above: a collapsed script shows only running, sleeping, waiting and failed calls, at most 5 (product: all calls while running, about 10); finished without a failure it is one row, with a failure the failed calls show; tapping a nested row shows arguments, error and subject but no result (a script's call rows store none); a status word sits under the nested call's name, not at the end of its line (no room at 360 dp); nested rows have no expand button. The cap and size limits of the call list are pid-ymrd.
