---
id: pid-h54s
status: closed
deps: []
links: [pid-pqqz]
created: 2026-12-29T23:41:23Z
type: bug
priority: 2
tags: [runtime-js, release-2-6]
---
# Keep staged changes when git checkout switches branches

checkout keeps isomorphic-git's rules (switch.ts, as planned for 2.6.0): a file that was changed and staged, but not committed, is replaced without a word when the branch it goes to has another version. Real git refuses. pull, merge and cherryPick already refuse, because they give the last commit's tree to the plan (SwitchOptions.head); checkout does not. isomorphic-git's own checkout does the same, so agents may rely on it: check the own-code guide.

The same is true of a new file that was staged and never committed: `checkout next` deletes it from the work tree, and only an object that nothing names is left (code review of PR 448, ran). Real git keeps it.

## Acceptance Criteria

A checkout that would lose a staged change names the file and changes nothing; force still replaces it. A new file that was staged and never committed stays, and stays staged.


## Notes

**2026-12-31T00:51:17Z**

2026-12-31, product manager: moved to 2.6.0, taken together with pid-rgqp. It meets the same bar: uncommitted work is replaced or deleted without a word where git refuses. It is not new in 2.6.0, so it does not hold the release on its own: if the fix is more than the small change it looks like (checkout giving the plan the last commit's tree, as pull and merge do), it goes back to 2.7.0 and the release goes without it.

**2026-12-31T01:23:05Z**

Done: checkout gives the plan the last commit's tree, as pull and merge do. Not with core.autocrlf: noted on pid-9szg.
