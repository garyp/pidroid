---
id: pid-rl03
status: closed
deps: []
links: []
created: 2026-12-25T08:39:06Z
type: feature
priority: 1
parent: pid-40lr
tags: [core, runtime-js, ux, daily-reliability]
---
# Move the on-device source folder to the new version after an app update

After an app update PiDroid adds the new version's source to /files/repos/pidroid as a tagged commit but never moves the user's branch, so the folder stays on the old version and the agent may read outdated code (design D6). Approved by the owner (Gary, 2026-12-25): when the current branch has nothing of the user's, move it forward to the new version automatically; otherwise tell the user it is behind and how to catch up. The on-device agent must be able to tell that the folder is behind. Never lose or move uncommitted edits (staged or unstaged), untracked files (including ones the new version would overwrite), ignored files, the user's commits or other branches; handle detached HEAD, a merge or rebase in progress, a switched branch, and a crash mid-update (idempotent on the next start). 2.1.0 data directories upgrade cleanly. Code: core/pidroid-core/src/jsbuild/repo.rs and reconcile.rs; design: docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md sections 1 and 4.

## Acceptance Criteria

On a 2.1.0 data dir updated to 2.2.0, an untouched source folder is at the new shipped commit; any folder with user work is byte-for-byte unchanged apart from added objects and refs, and the Inbox and the agent both learn it is behind. The design doc records the change to D6. Shown working on a run.cloud emulator.


## Notes

**2026-12-25T11:16:18Z**

Shown on a run.cloud emulator upgrading a v2.1.0 debug build: an untouched folder moved to the new commit (first start 339 ms, normal start 0 ms); an edited README stayed, with one Inbox item and the agent's note; the agent caught up through the git tool, keeping the edit, and the note went away.
