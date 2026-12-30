---
id: pid-ruzu
status: closed
deps: []
links: [pid-neg4, pid-ddfq, pid-qaov, pid-awkn]
created: 2026-12-29T13:55:12Z
type: feature
priority: 2
tags: [core, runtime-js, design, owner-observations, limits, release-2-6]
---
# Files of any size through pidroid:files, and git's 32 MB limits removed

Owner decision 40 (limits come from the environment). envFs reads and writes a file whole in one host call, so a file is limited to 32 MiB (MAX_CALL_BYTES). Make readFile and writeFile work in pieces, add Node's FileHandle (open, read, write, stat, close) to envFs (owner decision 39: the Node shape envFs already has), and add writing in pieces for /shared. Move the git extension's checkout, merge and push of large files onto handles. Design: docs/superpowers/specs/2026-12-29-files-in-pieces.md. The architect wrote the design, so a fresh reviewer checks it before it is built; it adds public surface (FileHandle on envFs, one core operation for /shared). See pid-neg4 (push over 32 MB by streaming request bodies), which this may cover in part: settle the split in the plan.

## Acceptance Criteria

A file larger than 32 MiB can be read, written and copied by an extension on a disk mount and on /shared; git checks out and pushes a file over 32 MB; a file too large for memory fails readFile with a message that says so and works through a handle; a full phone ends with a plain message and no half-written file; the known limits entry for git is updated.


## Notes

**2026-12-29T15:13:13Z**

grep reads a /shared file whole (core/pidroid-core/src/vfs/grep.rs, shared::MAX_SHARED_READ) and skips a larger one as skipped: "large", with a note in its output. When this ticket lifts the /shared limit, have grep read /shared in pieces and remove skipped: "large" (GrepFileResult, NotSearched's large reason, grep's structured output). Audit row 3 (/shared whole-file read).

**2026-12-29T17:27:37Z**

Part A (files in pieces) is built on branch claude/project-thread-ho193m, not merged: write handles, FileHandle, the 128 MiB storage reserve, git in /shared. The rest of the plan's parts B to D is open.

**2026-12-30T05:12:54Z**

grep reads a /shared file of any size from its descriptor, so skipped: "large" and "busy" are gone from GrepFileResult, NotSearched and grep's structured output.

**2026-12-30T09:36:00Z**

Done in PR #448.
