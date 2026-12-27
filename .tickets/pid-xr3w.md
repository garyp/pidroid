---
id: pid-xr3w
status: closed
deps: []
links: [pid-j4j6, pid-zb5j, pid-vys6, pid-9nrj]
created: 2026-12-27T11:29:00Z
type: feature
priority: 2
tags: [core, ui, ux, release-2-4]
---
# Start each new conversation in its own folder

**Agreed by the owner, 2026-12-27: build in 2.4.0, and keep the folder until its conversation is deleted (no timed clean-up).**

Owner, 2026-12-27: "An idea: I wonder if it would make sense for each conversation to start with its own temporary directory in the workspace rather than in the top level directory. So, it can still discover files and directories outside of its working directory, of course. But this way, each conversation starts out with a clean environment, and multiple conversations don't automatically try to reuse the same space."

## Background

Each conversation already has a folder (its `cwd`), default `/workspace`: docs/superpowers/specs/2026-12-15-pidroid-v2-conversation-folder-design.md. This changes only that default: no new mechanism.

## Proposed

- Rust's `new_conversation` with no folder creates `/workspace/conversations/<date>-<short id>` at creation. It is never named by title and never renamed.
- A missing folder under that prefix is recreated when the conversation is opened (a restore empties `vfs/workspace`, which backups exclude). Say this in docs/release/known-limits.md. D6 still holds for folders the user picked.
- `/workspace` stays a choice in the Folder row. Existing conversations stay in `/workspace`; no migration.
- Scheduled runs, subagents and child conversations or branches use the parent conversation's folder (check what the runtime passes for children). Runs with no conversation stay in `/workspace`.
- Unchanged: PiDroid's source (`/files/repos/pidroid`), `/files`, `/extensions`, drafts (`/workspace/skill-drafts`, `/workspace/ext-drafts`), `.tmp` and inbox attachments.
- The stats line treats the conversation's own default folder like `/workspace` (not shown).
- Reword the prompt line (`runtime-js/src/builtins/working-folder`): relative paths resolve here; files to keep or share belong at the top of `/workspace` or in `/files`; other conversations' folders are beside this one; drafts paths unchanged.
- No timed deletion. When delete-conversation exists (pid-j4j6), deleting removes the folder too; if it holds files the delete dialog says so. Empty folders may be removed silently.
- Approvals are unchanged (`/workspace` defaults cover subfolders). This is tidiness, not isolation, and copy must say so. Verify that no lasting permission is widened.

## Cost

- Main cost: a file saved in one chat is not found by name in the next.
- Main work: tests and journeys that assume relative paths resolve to `/workspace`.

## Views

The product manager recommends 2.4.0 as a small lane. The architect agrees it is only a new default, with no new mechanism.

## Acceptance Criteria

A new conversation starts in its own folder as described under Proposed, existing conversations stay in /workspace, and no lasting permission is widened.


## Notes

**2026-12-27T11:51:18Z**

Built: runtime-js/src/conversation-folder.ts; plan and decisions in docs/superpowers/plans/2026-12-27-conversation-own-folder.md. Deleting the folder with its conversation is pid-j4j6.
