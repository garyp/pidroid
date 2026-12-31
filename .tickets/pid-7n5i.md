---
id: pid-7n5i
status: open
deps: []
links: []
created: 2026-12-31T00:58:16Z
type: chore
priority: 3
tags: [review, release-2-8]
---
# Small gaps left by the 2.6.0 work

Found by the re-review of the slow 2.6.0 work (pid-bqtr, 2026-12-31), by reading the code.

1. runtime-js/src/builtins/git/switch.ts 'file in the way' still advises deleting an empty or cut file; since pid-rc6y that only applies to /shared and power cuts.
2. ui/android .../Attachments.kt stageEach no longer logs an unexpected failure.
3. ui/lib/.../full_text_page.dart: one failed read has no retry.
4. ui/lib/shell.dart: orphaned comment about 'Most files staged for one message'.
5. fs-search/index.ts: under /shared one unlistable subfolder fails the whole grep or find.
6. Scale tests (500,000 files and clones, pack past 2 GiB) are 'by hand for a release' but no checklist or script names them.
7. scripts/pr-checks.sh affected_tests selects nothing for a changed core/pidroid-core/tests module, core/runtime/src/child.rs or runtime-js/src/vfs-env.ts (see pid-gci3); the isomorphic_gits exclusion cites the closed pid-pvfa.


## Notes

**2026-12-31T01:07:02Z**

Code review of #437 (2026-12-31), two minor items. (a) agent.rs tell_dialog: a JS error while redelivering a stored dialog answer is only logged, so the dialog stays hidden until another start or Stop; reopen_input as the live path does. (b) ui_runs.rs is_shown with agent.rs: a second tap while an answer is in flight gets 'That dialog is not showing any more' for a visible dialog; return success when the ask is already answered.

**2026-12-31T04:57:29Z**

2026-12-31, item 1, in part (PR 489, product manager): checkout's refusal no longer advises deleting a cut file; it says to commit or stash first, or pass force: true. The refusals of pull, merge and cherryPick still end with the old sentence.
