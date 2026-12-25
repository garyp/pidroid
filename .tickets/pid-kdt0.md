---
id: pid-kdt0
status: closed
deps: [pid-yh90]
links: []
created: 2026-12-19T16:36:24Z
type: bug
priority: 2
parent: pid-40lr
tags: [core, ui, ux, security, owner-observations, daily-reliability]
---
# A tool writing many files asks for each file instead of once for the folder

Owner report (2026-12-18): "when you were trying to do the fresh clone, I got prompted whether to allow the git tool to access all the files under the cloned repository and I got a separate prompt for every single file under the .git directory. It should instead show me just one prompt for the directory and then be able to create and update all the files underneath without re-prompting me every time."

Context: cloning writes thousands of files under the target folder, most of them under `.git`, and each write currently produces its own approval card, so the user approves the same intent over and over.

Wanted: one approval for the folder an operation writes into, covering the files created and updated beneath it, with no further prompts for that operation's writes under that folder. The card should say which folder (and what the operation is). Denying stops the operation cleanly. The grant must be limited to that folder, must not authorize unrelated paths, and should be scoped or revocable (how long it lasts is for the implementer to decide).

Pointers: approvals and grants live in core/pidroid-core/src/broker (path.rs, grants.rs, approvals.rs); the git tool's filesystem declarations are in runtime-js/src/builtins/git/fs.ts.

Acceptance: cloning a repository asks at most once to allow writing the target folder and never prompts per file; denying stops the clone without an approval per file; the grant does not authorize writes outside that folder.

## Notes

**2026-12-24T15:46:39Z**

Product decision (2026-12-24): the folder approval covers the one operation unless the user picks a longer choice on the card. Depends on pid-yh90: both change how the broker matches grants.

**2026-12-24T15:50:08Z**

A one-time approval lasts at most 10 minutes after its call starts (LEASE_MS, core/pidroid-core/src/broker/mod.rs), so a long clone would ask again. The design has to account for that.

**2026-12-24T22:05:28Z**

A folder request (fs args {folder, op}) and the grant match 'files' (create and change in the folder and below, never removal) give the git tool one card per call; plan docs/superpowers/plans/2026-12-24-folder-approval.md. A once lease for it lasts until the call ends (24 h cap).

**2026-12-24T23:20:43Z**

Review found that a failed clone raised one removal card per file it cleaned up; a call may now remove what it created itself (Broker::note_made/made, in memory, disk mounts only). /shared is not tracked, so a failed clone there still asks to clean up.
