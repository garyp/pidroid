---
id: pid-0xor
status: closed
deps: []
links: []
created: 2026-12-30T03:21:52Z
type: bug
priority: 1
tags: [runtime-js]
---
# Two git calls at once can fail with "incorrect header check"

In v2.5.0 every read of a git pack shares one object for the entry header read last (runtime-js/src/builtins/git/entries.ts, `header`). `headerAt` fills it and its caller reads it after an await, so another git call in any repository can overwrite it in between: the first then reads its object by the other's header and fails with "inflate: incorrect header check" or "The repository's data is damaged". Any command that reads packed objects can hit it (objects.ts, receive.ts), when two run at the same time, from one script, or from two conversations.

## Acceptance Criteria

Readers of packs that run interleaved each use their own header, with a test that fails without the fix.


## Notes

**2026-12-30T04:11:51Z**

Checked against v2.5.0 with overlapping git calls. Most failures come before anything is written: nothing changes and a retry works; a failed clone removes its folder. It can also fail later, or not at all: (1) checkout, pull, fastForward and cherryPick can stop after some files are written, and the last three have by then moved the branch, so the next commit from the stale index reverts what was pulled or picked. Checking the branch out again without force repairs all four and keeps uncommitted edits; retrying works for all but cherryPick, which refuses. (2) fetch with a depth can mark a commit shallow that is not, which hides its history until a deeper fetch. (3) A read can give wrong bytes with no error, when two deltas have headers of the same shape: 5 of 192,000 reads in a repository made for it. No uncommitted edit was lost and git fsck was clean in every run.

**2026-12-30T04:29:09Z**

Review found a second race with its own cause, also in v2.5.0: isomorphic-git reads .git/shallow before it asks the server and writes it whole after the answer, so of two fetches (or a pull and a fetch) at once in one shallow repository the first one's boundary was lost, and git fsck and log then failed on its missing parents. Fetches into one repository take turns (fetchTurns in pace.ts).

**2026-12-30T08:58:59Z**

Owner, 2026-12-30: "The git fix can wait until 2.6.0". So there is no 2.5.1. Product manager's application: the 2.6.0 release notes must name this fix, and tell a 2.5.0 user who saw a git step fail to check the folder out again.
