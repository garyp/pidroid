---
id: pid-c65p
status: closed
deps: []
links: []
created: 2026-12-26T21:34:18Z
type: task
priority: 1
parent: pid-2jly
tags: [conversation-and-approvals]
---
# Release 2.3.0

Release 2.3.0 (epic pid-2jly), following docs/release/checklist.md. The owner publishes the draft.

Scope check of pid-2jly (2026-12-26, from main at 391b3879): every child is closed except pid-liy3 (a P3 follow-up outside the release) and pid-o2ox (a release check: update from 2.2.0 lets a stopped tool wrapper run), which is done as part of this release.

## Acceptance Criteria

docs/release/checklist.md is done through a saved draft release v2.3.0: section 1 (dependencies, tests, data compatibility, changelog, no older draft, version PR) and section 2 (the Release workflow run passes and saves the draft). The owner then tries it and publishes (section 3).


## Notes

**2026-12-27T02:14:11Z**

Tested c58cf475 (2026-12-27). The full suite ran at 754b24cc (PR #266) with two flaky reruns; #267 (notices), merged after it, was covered by its PR checks and by the emulator and upgrade builds, not by a second full run. Emulator: all 46/46; all 61 ui journeys passed at least once across runs (share_own_change hit the pid-er1p tunnel drop). UPGRADE TEST PASSED. The licenses page lists lit and validate-color.

**2026-12-27T11:25:57Z**

2.3.0 published on 2026-12-27, tag v2.3.0 (e956f53a7e3d484c148d362947f649a5d6decc68). The released APK's SHA-256 (99a646bd9b5ad731058c87edc9aef93d33f45c4a599603316c2f1f8d2fc47c8b) matches the release notes, and it is signed with the release certificate. The owner is testing the published version (pid-dzh4). After-release steps done: both APKs saved for the next upgrade test, datadir-2.3.0 fixture added (with pid-nwc3, PR #297).
