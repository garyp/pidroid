---
id: pid-ijob
status: closed
deps: []
links: []
created: 2026-12-30T11:42:12Z
type: bug
priority: 2
tags: [tests, flaky, release-2-6]
---
# Flaky: a_stopped_pull_says_what_it_did fails about 1 run in 3

runtime-js/test/git-switch.test.mjs: in a cloud container the run after a pull stopped part way says 'Your local changes to the following files would be overwritten by checkout: stopped/f38'. Seen 2026-12-30 in scripts/pr-checks.sh and in 1 of 3 runs of the test alone (node --test --test-name-pattern=a_stopped_pull test/git-switch.test.mjs), with git code identical to main.


## Notes

**2026-12-30T14:31:42Z**

Cause: apply (git/switch.ts) wrote files under the call's stop signal. A write that a Stop reaches mid-way can be left part done: the tests' Node env leaves an empty file, which the rerun counts as the user's change. On the device a vfs_write is carried out whole but the stopped call answered before it landed. apply's writes now take no stop signal and stop between writes, as checkoutNew does. a_stop_leaves_each_file_of_a_switch_whole fails deterministically without the fix; 40 of 40 runs of both tests passed with it.
