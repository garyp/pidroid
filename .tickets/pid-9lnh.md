---
id: pid-9lnh
status: closed
deps: []
links: []
created: 2026-12-25T08:27:37Z
type: chore
priority: 1
parent: pid-40lr
tags: [docs, daily-reliability]
---
# Refresh the known limits with the 2.2.0 changelog, covering everything since v2.0.0

Owner, 2026-12-25: "Yes refresh the known limits as part of the release process. Probably at the same time as the change log gets updated." docs/release/checklist.md (Changelog step) covers each release from the last v* tag, but 2.1.0 shipped the 2.0.0 text of docs/release/known-limits.md unchanged, so the first refresh, in the 2.2.0 version PR, must check everything since v2.0.0, not only since v2.1.0. Open tickets that ask for a limit to be recorded there: pid-0j5d (Home pins partly applied), pid-e5em (M8: restoring a backup activates its generation without a card); check they still hold.

## Acceptance Criteria

The 2.2.0 version PR has docs/release/known-limits.md checked against every change since v2.0.0, and updated where limits were added, changed or are gone.


## Notes

**2026-12-26T08:47:45Z**

Owner, 2026-12-26: docs/release/known-limits.md now lists only major or surprising limits. The list was cut from 81 entries to 19; removed gaps are in tickets (pid-saob, pid-3vtt, pid-kzvg, pid-ck42 and the existing ones).

**2026-12-26T14:49:46Z**

Done in PR #227 (the 2.2.0 changelog and known limits), released in v2.2.0.
