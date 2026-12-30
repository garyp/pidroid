---
id: pid-qvnz
status: open
deps: []
links: []
created: 2026-12-28T22:42:03Z
type: bug
priority: 2
tags: [ui, ux]
---
# Show a tool call the user stopped as Stopped, not Failed

Every tool call that Stop aborts while it runs shows 'Failed' in red on its row (seen with a git clone). Pi Durable's tool abort settles the call with an isError result (diagnostic code 'aborted'; harness/tool.ts abort handler), and ui/lib/conversation/overlay.dart callStatus maps any isError result to 'error'. Fix for all tools, not one: carry the aborted outcome through the feed (runtime-js/src/ui-feed.ts) so the row says it was stopped, as a nested call's 'cancelled' status and a run's 'Stopped.' line do.

## Acceptance Criteria

A direct tool call ended by Stop does not show Failed or the error colour, live and after a restart.


## Notes

**2026-12-30T09:35:59Z**

2026-12-30, from PR #448: a git checkout, pull, merge, cherryPick or abortMerge that the user stops says in its result what it did ("Stopped. The branch has not moved, but some files were already changed. ...", runtime-js/src/builtins/git/stopped.ts), also in the result of the script that made it. Its row still says Failed: ui/lib/conversation/overlay.dart callStatus does that for every tool, so the fix belongs here.
