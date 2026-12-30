---
id: pid-zf8v
status: open
deps: []
links: []
created: 2026-12-30T12:33:54Z
type: bug
priority: 2
tags: [flaky]
---
# a_stopped_pull_says_what_it_did failed once in the full runtime-js run

runtime-js/test/git-switch.test.mjs, 2026-12-30, on claude/npm-loader rebased on main 7631d37f, during scripts/pr-checks.sh: the second pull after a stop refused with 'Your local changes to the following files would be overwritten by checkout: stopped/f38'. It passed 3 times alone and in the next full run. f38 is the file at about where the test stops the pull (40th write), so a write may still be in flight when the stop is reported.

## Acceptance Criteria

The cause is found and the test or the pull is fixed.

