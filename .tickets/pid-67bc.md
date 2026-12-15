---
id: pid-67bc
status: open
deps: [pid-c59s]
links: []
created: 2026-12-15T04:33:23Z
type: chore
priority: 3
tags: [runtime-js, phase-7c, review]
---
# Small tickets-tool leftovers from the Phase 7c review

From the Phase 7c task and final reviews (2026-12-15), runtime-js/src/tickets/ and src/builtins/tickets/:
- closed: the default limit of 20 disappears when type or parent is given; a negative limit drops rows.
- The cycles view of ticket_list silently ignores filters (say so, or refuse filters there).
- ready and blocked read and parse every ticket twice (commands.ts).
- show's parent-title annotation is lost on CRLF files (commands.ts parent lookup).
- Cycle detection can't see a ticket file with no id: line.
- link with fewer than two distinct ids says All links already exist instead of a usage error; it saves tickets one at a time.
- An empty assignee filter is ignored, so unassigned tickets can't be listed.
- create on a missing dir creates dir itself, beyond the declared .tickets write.
- Test gaps: putBlock edge cases; a diamond-heavy dep tree.


## Notes

**2026-12-15T04:39:34Z**

Fix-wave re-review minors: the create doc comment in runtime-js/src/tickets/commands.ts and the comment before the by-hand priority rewrite in runtime-js/test/tickets-commands.test.mjs run past 120 columns; blockText accepts '--- ' (trailing spaces), which tk's parser may also read as a frontmatter marker.
