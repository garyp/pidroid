---
id: pid-29bg
status: closed
deps: []
links: []
created: 2026-12-29T21:19:10Z
type: bug
priority: 1
tags: [tests, core, release-2-6]
---
# large_diff_is_cut_and_cards_are_cached fails: a cut extension diff is a byte over the test's bound

pidroid-core/tests/ext_propose.rs:836 asserts card.diff.len() <= MAX_DIFF_BYTES + 64 (262208) and gets 262209, every run (seen 2026-12-29, on main at 662dcb80 plus a change that does not touch proposals). Since #412 (pid-vx0r) source_diff leaves whole lines out and marks them ('… N lines not shown'), and those marks are not within MAX_DIFF_BYTES plus the test's margin. PR CI's quick tier does not run this test. Decide whether the marks should count toward the cap or the test's bound is wrong.

