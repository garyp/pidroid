---
id: pid-8ljx
status: in_progress
deps: [pid-40lr]
links: []
created: 2026-12-26T08:17:36Z
type: chore
priority: 2
parent: pid-2jly
tags: [runtime-js, ux, owner-observations, conversation-and-approvals]
---
# Rename the delete_file and move_file tools to delete and move

Owner, reviewing the 2.2.0 release notes (2026-12-26): 'do they operate on directories too or only on files? If they operate on directories the _file suffix in the tool name is confusing. I'd name them delete and move instead, similar to the existing read, write, etc names.'

They do work on folders: delete_file removes a folder with recursive, and move_file moves one (runtime-js/src/builtins/fs-tools/index.ts; capabilities in runtime-js/src/approvals.ts). Rename both, in the tool definitions, the capability declarations, the agent docs and the tool labels the user sees ('Delete file', 'Move file' become wording that fits folders too).

2.2.0 ships the old names, so cover what it left behind: an installed extension that defines its own delete or move tool is handled as one with delete_file or move_file is today (turned off with a notice), an extension that wraps or hooks the old names keeps working or is told, and saved approvals keep applying (they are keyed by request, not tool name; confirm with a test). Old conversations that show the old names stay readable.

## Acceptance Criteria

The agent's tools are named delete and move; a permission saved on 2.2.0 for deleting or moving still applies; an installed extension with a tool of the same name is handled with a notice. Shown on a run.cloud emulator, with a release-note line.


## Notes

**2026-12-26T08:24:54Z**

Owner, 2026-12-26: 'Rename in the next version so we can get 2.2.0 out without more rebuilds and tests.' So this is 2.3.0, and 2.2.0 ships the old names. The plan must say what happens to each thing 2.2.0 users may have that uses the old names, and test it:
- installed extensions that hook or wrap delete_file or move_file (beforeTool, afterTool, wrapTool by name): they keep working on the new names or the user is told which extension stopped matching;
- saved code mode scripts, schedules and skills that call tools.delete_file or tools.move_file: either the old names keep working as aliases for a release, with the agent told to use the new ones, or the call fails with a message that names the new tool. Prefer the alias if it is cheap, and say which in the PR;
- old conversation rows that show a delete_file or move_file call keep their label and view;
- the release notes name the rename.
