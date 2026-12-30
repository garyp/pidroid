---
id: pid-dkz0
status: open
deps: []
links: []
created: 2026-12-30T23:13:04Z
type: chore
priority: 3
tags: [tests, runtime-js, flaky]
---
# git-push.test.mjs stop_ends_a_push can fail with 'aborted' instead of 'stopped'

In scripts/pr-checks.sh on a 4-core cloud container (2026-12-30) the push that was stopped answered 'Error: aborted' (thrown from Pages.load while reading a loose object) and not the text matching /stopped/ (runtime-js/test/git-push.test.mjs:261). Alone and in the next full run it passed.

## Acceptance Criteria

A stopped push answers the same way wherever the abort lands, and the test does not fail from timing.

