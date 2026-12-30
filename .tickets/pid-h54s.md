---
id: pid-h54s
status: open
deps: []
links: [pid-pqqz]
created: 2026-12-29T23:41:23Z
type: bug
priority: 2
tags: [runtime-js, release-2-7]
---
# Keep staged changes when git checkout switches branches

checkout keeps isomorphic-git's rules (switch.ts, as planned for 2.6.0): a file that was changed and staged, but not committed, is replaced without a word when the branch it goes to has another version. Real git refuses. pull, merge and cherryPick already refuse, because they give the last commit's tree to the plan (SwitchOptions.head); checkout does not. isomorphic-git's own checkout does the same, so agents may rely on it: check the own-code guide.

The same is true of a new file that was staged and never committed: `checkout next` deletes it from the work tree, and only an object that nothing names is left (code review of PR 448, ran). Real git keeps it.

## Acceptance Criteria

A checkout that would lose a staged change names the file and changes nothing; force still replaces it. A new file that was staged and never committed stays, and stays staged.

