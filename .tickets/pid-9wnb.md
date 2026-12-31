---
id: pid-9wnb
status: in_progress
deps: []
links: []
created: 2026-12-31T00:58:16Z
type: bug
priority: 1
tags: [runtime-js, review, release-2-6]
---
# git merge: say which files it did not text-merge, and stop refusing small files

Found by the re-review of the slow 2.6.0 work (pid-bqtr, 2026-12-31), by reading the code.

runtime-js/src/builtins/git/merge.ts: past MAX_POINTS (150,000, measured with 5.5 MB files) a file both sides changed is a conflict that holds only our version, with no conflict markers, under the ordinary 'fix conflicts' message. With abortOnConflict: false, add and commit then drops their side without a sign. A reviewer's desktop script with copies of this code found a 1,000-line file with about 390 lines replaced on one side and one distant line on the other passes the limit (git merge-file merges it cleanly); not measured in QuickJS. 2.5.0 had no such limit, so this is new in 2.6.0.

Do: (1) name the files not text-merged, say they hold only our version and where theirs is; (2) re-measure the limit for small files in QuickJS, raise it, add the case as a test; (3) correct docs/release/known-limits.md ('a very long text' is really many changed lines). Lifting the limit is pid-w1qd.

## Acceptance Criteria

A merge never leaves a file with only one side without saying so by name, and the 1,000-line case merges.


## Notes

**2026-12-31T01:05:09Z**

2026-12-31, product manager: P1 for 2.6.0. It is new since 2.5.0 and can lose the other side's changes, so it holds the release.
