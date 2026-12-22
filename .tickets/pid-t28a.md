---
id: pid-t28a
status: closed
deps: []
links: [pid-9s9q]
created: 2026-12-22T08:37:25Z
type: bug
priority: 0
external-ref: gh-155
parent: pid-ao7l
tags: [core, release-ci]
---
# Migrate 2.0.0's policy.db and surfaces.db

Phase 8 (PR #148), merged after the 2.0.0 release, bumped policy.db from schema 10 to 13 (ext_runs, its dialog columns, the SourceUpdate notice rename) and surfaces.db from 2 to 3 (ui_slots) with no migration, and re-captured the datadir-2.0.0 fixture at the new versions. A build from main refused a 2.0.0 install's data with the 'Clear storage' error (AGENTS.md 'Data compatibility'). Found rebasing PR #155 onto main (2026-12-22).

## Acceptance Criteria

A 2.0.0 data directory and a 2.0.0 export open and restore on main: both stores migrate 2.0.0's versions, tested on the datadir-2.0.0 fixture captured from the v2.0.0 tag.


## Notes

**2026-12-22T08:37:25Z**

Fixed in PR #155: policy.db 10 -> 13 (creates ext_runs, renames SourceEditsParked notices) and surfaces.db 2 -> 3 (creates ui_slots), each in one transaction; restore accepts a 2.0.0 archive checked against 2.0.0's schema; read-only readers treat an unmigrated 2.0.0 file as having no runs or slots. format_versions_pinned pins the fixture to 2.0.0's versions.
