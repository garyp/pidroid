---
id: pid-c4ex
status: closed
deps: []
links: [pid-5k3b]
created: 2026-12-29T13:53:43Z
type: bug
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, ui, core, runtime-js, release-2-6]
---
# Say what was left out wherever something is cut

Silent or dead-end cuts other than review diff lines (pid-vx0r): own-code card commit messages (20, 200 characters), conflict list at 100, MCP tools past 256, skills past 100, skill folder listing, the Activity page at 200 rows, chart series cut at 500 points, pie shares computed over the kept slices only (ui/lib/charts/chart_spec.dart), the open-link notification URL cut at 200 characters, approval card arguments, a read of a line over 50 KB suggesting bash. The rows marked SILENT in the audit are the list; take each cap's removal or paging with it where that is small. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Each row marked SILENT that has no ticket of its own either shows everything or says what is missing.


## Notes

**2026-12-29T15:13:13Z**

Also: the file listing of grep and find (core/pidroid-core/src/vfs/list.rs) leaves out unreadable directories and files, and names that are not UTF-8, without saying so.

**2026-12-30T08:15:24Z**

Closed with both pull requests of docs/superpowers/plans/2026-12-30-pid-c4ex.md. Rows left to other tickets are in the plan's "Excluded, with owners" table; the own-code card's cuts are with pid-c5au.
