---
id: pid-vpg1
status: open
deps: []
links: [pid-ncm5]
created: 2026-12-30T19:14:54Z
type: bug
priority: 3
tags: [runtime-js, release-2-7]
---
# git stash push loses changes to ignored tracked files and file modes

Seen in Node tests of the git tool (isomorphic-git 1.46.0, same code in 1.47.2; not checked on a device). (1) A tracked file that is also ignored: push leaves it out of the stash and then reverts it, so its change is lost and pop does not bring it back. (2) An executable file comes back from pop as 100644 (writeTreeChanges sets every blob's mode to 100644, so symlinks are likely affected too; not tested). (3) The reflog entry has the email without angle brackets, so real git's stash list shows none of the tool's stashes. pid-ncm5 replaces isomorphic-git's stash; (1) may deserve a fix or refusal sooner.

## Acceptance Criteria

push then pop restores every change and mode, or push refuses before changing anything; real git lists the tool's stashes.


## Notes

**2026-12-30T21:27:05Z**

2026-12-30, review of pid-m0sq (Node tests): pop and apply of the tool's own stash fail partway, keeping the stash, when it removes a folder (ENOTEMPTY: rmdir runs before the files are removed) or turns a file into a folder or back (EEXIST, EISDIR). The same for a real git stash of staged changes of these kinds.

**2026-12-31T03:27:51Z**

2026-12-31, review of PR 489: an uncommitted chmod +x on a file the stash writes is lost on pop (the file comes back 644, seen in a Node test). The refusal of pid-rgqp compares content only. The same on main before it.
