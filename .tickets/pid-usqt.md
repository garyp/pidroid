---
id: pid-usqt
status: open
deps: []
links: [pid-7j08]
created: 2026-12-29T13:53:43Z
type: chore
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, core, runtime-js, ui, release-2-8]
---
# Remove the small limits that guard nothing

The entries with verdict Remove in the audit that no other ticket here covers, for example the 64 MiB DecompressionStream total. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Each Remove entry is removed or has a recorded reason to stay.


## Notes

**2026-12-30T01:38:58Z**

The device share action's 64 MiB cap has its own ticket, pid-7j08.
