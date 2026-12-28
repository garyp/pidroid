---
id: pid-ymrd
status: closed
deps: []
links: []
created: 2026-12-27T11:46:18Z
type: bug
priority: 3
parent: pid-tg2e
tags: [ui, runtime-js, release-2-5]
---
# List every nested call of a long script in the chat

The chat's nested call rows (pid-dtdj) read a row's details.calls, built in runtime-js/src/ui-feed.ts, which has two limits. (1) While a script runs, the feed lists only its first MAX_SLOT_CALLS (64) calls, so a running, waiting or failed call after them is hidden. (2) A finished result whose details are over MAX_UI_JSON (64 KiB) keeps only callSummary and renders: every call row is lost. A running script's list has no such fallback: if 64 rows with long non-ASCII error previews pass 64 KiB, the live row loses its details until the script ends.

## Acceptance Criteria

A long script's running, waiting and failed calls stay listed, live and after it finishes, with the details still bounded.


## Notes

**2026-12-27T16:18:57Z**

Product (2026-12-27, accepting pid-dtdj): while a script is still running, the ten rows shown should favour the newest calls, so the user sees what is happening now and not only the first ten.

**2026-12-27T22:38:05Z**

A list over its bound keeps unfinished calls first, then failed, pending, cancelled and the newest others (ui-feed.ts fitCalls), and the row counts the rest. Running script: 64 rows and 64 KiB of details. Finished result: 64 KiB. Past the bound, the oldest rows of the lowest rank are not listed (beyond 64 unfinished calls, a running script leaves out the oldest of those too).
