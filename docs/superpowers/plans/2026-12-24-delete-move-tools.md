# Delete and move tools (pid-fuhk, pid-omu6)

**Goal:** the agent can delete a file or folder and move or rename one, under the same gate and audit as a write.

**Upstream:** `@earendil-works/pi-durable` 1.11.0 (`dist/tools/`: bash, edit, read, write) and
`@earendil-works/pi-coding-agent` 1.11.0 (`dist/core/tools/`: bash, edit, find, grep, ls, powershell, read, write),
both the latest published on 2026-12-24, ship no delete or move tool. pi-durable's `ExecutionEnv` has
`remove(path, {recursive, force})` and `renameFile`, which replaces its destination.

## Design

- `fs-tools` adds `delete_file {path, recursive?}` and `move_file {from, to}`. Codemode reaches both as nested tool calls.
- `delete_file` is `env.remove`. A folder, even an empty one, needs `recursive: true`. `/shared` files can be deleted.
- `move_file` is a new host function, `vfs_move`, behind `VfsExecutionEnv.moveFile`. It never replaces
  (`rename_no_replace`, so there is no check-then-rename race), stays inside one top-level mount, creates the
  destination's missing parent folders (the agent has no mkdir tool) and removes them again if the move fails.
  It is not offered for `/shared`: the provider has no rename (follow-up ticket).
- `vfs_rename` keeps replacing: atomic writes depend on it.
- Declarations (`approvals.ts`): `delete_file` writes `path`; `move_file` writes `from` and `to`. A call Rust refuses before
  authorizing (a mount or shared-tree root, a move across mounts or on `/shared`) declares nothing, so it shows no
  card for something that cannot happen.
- Permission for a folder's own path is not permission to take away what is in it: an exact grant on a folder (a
  lasting answer on a card that named it) covers that path only. A recursive `vfs_remove` and a folder `vfs_move`
  and a folder `vfs_rename` therefore need `write` on its contents (`/fs<folder>/`, `broker::path::fs_contents`), which a grant below the folder or on a folder above covers, and its card says
  "delete or move everything in <folder>".
- On `/shared` a folder, even an empty one, needs `recursive` (`SafFs.remove`).
- An installed extension with a tool named `delete_file` or `move_file` stops loading, with the usual notice: release notes.
- No stored format changes.

## Tasks

1. Rust `vfs_move`: tests in `core/pidroid-core/tests/vfs.rs`, then `vfs/ops.rs`; host table fixture.
2. Runtime: tests for declarations, subjects, tool views and behaviour, then `vfs-env.ts`, `fs-tools`, `approvals.ts`.
3. Code review, emulator check.
