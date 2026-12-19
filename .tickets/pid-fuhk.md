---
id: pid-fuhk
status: open
deps: []
links: []
created: 2026-12-19T17:04:00Z
type: bug
priority: 2
tags: [runtime-js, core, security, owner-observations]
---
# The agent cannot delete files

Owner report (2026-12-19): there is no way for the agent to delete files. Asked to settle: should deletion be its own tool, part of the write tool, or a Node.js-compatible fs API limited to codemode for advanced operations such as deleting?

Today: the agent has read, write and edit (runtime-js/src/builtins/fs-tools/index.ts) and nothing else. Deletion already exists underneath: the broker's write verb covers "create, change or delete data" (core/pidroid-core/src/broker/path.rs), the VFS has remove with recursive/force and refuses mount roots (core/pidroid-core/src/vfs/ops.rs), and pi-durable's ExecutionEnv has remove(path, {recursive, force}) and renameFile. Only no tool exposes it. Codemode has no filesystem of its own; its only authority is relaying tool calls.

Wanted: the agent can delete a file, or a directory with an explicit recursive, inside the same permission model as writes (approval card, audit, path limits), and codemode scripts can do the same through the tool relay.

Open questions: an explicit remove/delete tool of its own, or an option on write; and whether a Node-compatible fs API in codemode is wanted for advanced operations, given codemode's zero-authority design (a fs there would either bypass the tool gate or be a facade over tool calls). Check whether pi-durable or pi-coding-agent now ships a delete tool to use as-is first.

Acceptance: the agent can delete a file, and a directory with explicit recursive; the delete asks for approval like a write and is audited; a mount root is refused; codemode can delete through the tool relay; nothing outside permitted paths can be deleted.
