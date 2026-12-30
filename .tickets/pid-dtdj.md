---
id: pid-dtdj
status: closed
deps: []
links: [pid-k9ex, pid-wqqs, pid-vugn]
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

Implemented on claude/project-thread-uq964f (architect's design): nested rows drawn natively from details.calls (spec 7.6 'A tool's own calls'); not yet reviewed by product, so still open. Where the first cut differed from the product note is superseded by the note below.

**2026-12-27T13:11:30Z**

Reworked to the product note. Where it still differs: a nested row opens its arguments and error but no result (a script's call rows store none, and Pi Durable keeps none); nested rows have no expand button (a tap on the line opens them). Choices for product: more than ten waiting, failed or running calls are cut too (waiting, then failed, then running or sleeping, newest first), so a long failing script does not flood; a finished, expanded script picks its ten the same way; a cancelled call is not treated as failed; collapsing the script cuts the list to ten again. A running script's list still stops at 64 calls (pid-ymrd).

**2026-12-27T14:22:37Z**

Emulator check (2026-12-27, 411 dp): a nested call waiting for approval, under a script that also says Waiting for you, is cut to 'Fetch web…' with no summary (the approval card below shows the URL); it would be shorter still at 360 dp. A running one can show only the start of its URL. Screenshots: project files pid-dtdj/. The script line's wrong 'Waiting for you' while parked is pid-c1uu.

**2026-12-27T14:54:08Z**

Review findings fixed. Shortened arguments are labelled; a running call's long values are cut inside the JSON (`argsCut`); cut arguments of a finished call are closed again for the summary; a reported `waiting` reads "Waiting" (on script and direct rows too, which also settles pid-c1uu); a nested call waiting for approval shows only the hand. At 360 dp such a row shows its whole name but only a few characters of the summary: the script line's "Waiting for you" column narrows the nested rows too.

**2026-12-27T16:18:57Z**

Accepted by product on emulator screenshots (2026-12-27). Follow-ups: pid-k9ex, pid-ymrd.
