---
id: pid-fuhk
status: in_progress
deps: []
links: [pid-omu6]
created: 2026-12-19T17:04:00Z
type: bug
priority: 2
parent: pid-40lr
tags: [runtime-js, core, security, owner-observations, daily-reliability]
---
# The agent cannot delete files

Owner report (2026-12-19): there is no way for the agent to delete files.

Today: the agent has read, write and edit (runtime-js/src/builtins/fs-tools/index.ts) and nothing else. Deletion already exists underneath: the broker's write verb covers "create, change or delete data" (core/pidroid-core/src/broker/path.rs), the VFS has remove with recursive/force and refuses mount roots (core/pidroid-core/src/vfs/ops.rs), and pi-durable's ExecutionEnv has remove(path, {recursive, force}). Only no tool exposes it. Codemode has no filesystem of its own; its only authority is relaying tool calls.

Wanted: the agent can delete a file, or a directory with an explicit recursive, inside the same permission model as writes (approval card, audit, path limits), and codemode scripts can do the same through the tool relay.

Owner decision (2026-12-19): an explicit remove/delete tool of its own, not an option on write, using the existing capability gate. No Node-compatible fs API in codemode for now: the owner's idea was a wrapper over the same gate rather than separate authority, and it is not needed yet. A rename/move tool is wanted too (pid-omu6). Check whether pi-durable or pi-coding-agent now ships a delete tool to use as-is first.

Acceptance: the agent can delete a file, and a directory with explicit recursive; the delete asks for approval like a write and is audited; a mount root is refused; codemode can delete through the tool relay; nothing outside permitted paths can be deleted.
