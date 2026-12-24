---
id: pid-omu6
status: in_progress
deps: []
links: [pid-fuhk]
created: 2026-12-19T19:53:20Z
type: feature
priority: 2
parent: pid-40lr
tags: [runtime-js, core, security, owner-observations, daily-reliability]
---
# Add a rename/move tool

Owner request (2026-12-19): alongside the new delete tool (pid-fuhk), add a rename/move tool too.

Today: the VFS has rename authorized as a write (core/pidroid-core/src/vfs/ops.rs), and pi-durable's ExecutionEnv has renameFile, but no tool exposes either; the agent has only read, write and edit (runtime-js/src/builtins/fs-tools/index.ts).

Wanted: the agent can rename or move a file or directory within the permitted paths, inside the same permission model as writes (approval card, audit, path limits), with a clear result or error. It should be usable from codemode through the tool relay. Check whether pi-durable or pi-coding-agent now ships such a tool to use as-is first.

Open questions: overwrite policy when the destination exists; whether moving across mounts is supported or refused clearly; whether directories are allowed and with what recursion; one tool (from/to) rather than separate rename and move tools.

Acceptance: the agent renames or moves a file within permitted paths and the move asks for approval like a write and is audited; a mount root and paths outside the permitted set are refused; a failed move leaves both paths unchanged; codemode can do it through the tool relay.

## Notes

**2026-12-24T15:46:39Z**

Product decisions (2026-12-24): one tool (from, to) for files and directories; it never overwrites an existing destination; a move between top-level mounts is refused with a clear error.
