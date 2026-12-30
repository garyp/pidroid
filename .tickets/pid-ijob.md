---
id: pid-ijob
status: in_progress
deps: []
links: []
created: 2026-12-30T11:42:12Z
type: bug
priority: 2
tags: [tests, flaky, release-2-6]
---
# Flaky: a_stopped_pull_says_what_it_did fails about 1 run in 3

runtime-js/test/git-switch.test.mjs: in a cloud container the run after a pull stopped part way says 'Your local changes to the following files would be overwritten by checkout: stopped/f38'. Seen 2026-12-30 in scripts/pr-checks.sh and in 1 of 3 runs of the test alone (node --test --test-name-pattern=a_stopped_pull test/git-switch.test.mjs), with git code identical to main.

