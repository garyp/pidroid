---
id: pid-yfip
status: open
deps: []
links: []
created: 2026-12-29T20:11:53Z
type: bug
priority: 3
tags: [core, tests]
---
# ext_propose::large_diff_is_cut_and_cards_are_cached fails on main: the diff is one byte over its bound

Found 2026-12-29 on main at 7d62d58b (and on the review notification branch, with the same number): the test asserts card.diff.len() <= MAX_DIFF_BYTES + 64 and gets 262209, one byte more. It fails every time. The pull request checks do not run it (it is not in the quick tier), so main reads green; the release's full suite does. Likely from pid-vx0r (#412), which shows every diff line whole: a line that does not fit is left out and a shorter later one still fits, so more than one '… N lines not shown' / '… N more lines' marker can follow the cap, which the test's 64 bytes do not cover. Not confirmed. Decide whether diff_detail (ext/proposal.rs) should count its marker lines in the cap or the test should allow for them.

## Acceptance Criteria

The test passes, and the bound it asserts is the one diff_detail keeps.

