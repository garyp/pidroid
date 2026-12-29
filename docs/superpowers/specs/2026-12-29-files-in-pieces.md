# Files of any size through `pidroid:files` (owner decision 40)

Software architect, 2026-12-29. A design note and ticket text for 2.6.0. No code; nothing run. Numbers from the
limits audit (pid-933s, main 1cc7c18). I wrote it, so a fresh reviewer checks it before building.

## Today

`envFs` reads and writes a file whole, up to 32 MiB. The number is `MAX_CALL_BYTES`, the most one host call carries
(`core/runtime/src/runtime/mod.rs:108`, mirrored in `runtime-js/src/vfs-env.ts:39`; whole reads refused at
`vfs-env.ts:453`, one write or append at `:471`, Rust at `vfs/ops.rs:116`, `/shared` reads at
`vfs/shared.rs:232`). The git tool's "cannot check out a file over 32 MB" and "cannot push more than 32 MB at once"
follow from it. Binary readers already read by offset. Writes can append on disk mounts; `/shared` cannot.

This is the owner's example in small: a whole file crosses in one message, so the message size became the file
size limit.

## Design

1. **`MAX_CALL_BYTES` stays, as a piece size.** It bounds one message, not a file.
2. **`readFile` and `writeFile` work in pieces underneath.** `readFile` reads by offset and joins; `writeFile`
   writes the first piece and appends the rest, to a temporary name that is renamed at the end, so a failure leaves
   the old file. Their ceiling becomes the JavaScript heap, which is the real resource for "the whole file in
   memory". The error says the file does not fit in memory, not "32 MiB".
3. **A way to never hold the whole file: Node's `FileHandle`.** By owner decision 39 the file area follows Node's
   `fs.promises`, so add its own answer: `open(path, flags)` giving a handle with `read(buffer, offset, length,
   position)`, `write(...)`, `stat()` and `close()`. No new shape of our own. The git extension then checks out and
   packs large files through a handle, and its two 32 MB limits go; what remains is storage.
4. **`/shared` needs writing in pieces.** Today it cannot append. Add one VFS operation for it (an open document
   written piece by piece and committed at the end). This is the only new core operation in the note.
5. **Kept, with the reason:** 16 reads at once per extension and 64 in all (they protect the file system's open
   readers from one extension, as `files.ts` says). Open handles count against the same turns.
6. Upstream first: check what Pi Durable's `ExecutionEnv` offers for partial reads and writes in its current
   version before adding anything beside it, and cite it in the plan.

## New surface

`open` and the `FileHandle` members in the object `envFs` returns (Node's names); one VFS operation for writing a
`/shared` file in pieces. Removed: the 32 MiB limit on `readFile` and `writeFile`.

## Ticket text

**Title:** Files of any size through `pidroid:files`, and git's 32 MB limits removed (OD-40)

**Body:** `envFs` reads and writes a file whole in one host call, so a file is limited to 32 MiB
(`MAX_CALL_BYTES`). Make `readFile` and `writeFile` work in pieces, add Node's `FileHandle` (`open`, `read`,
`write`, `stat`, `close`) to `envFs`, and add writing in pieces for `/shared`. Move the git extension's checkout,
merge and push of large files onto handles. Design: `files-in-pieces-design-note.md`.

**Acceptance:** a file larger than 32 MiB can be read, written and copied by an extension on a disk mount and on
`/shared`; git checks out and pushes a file over 32 MB; a file too large for memory fails `readFile` with a message
that says so and works through a handle; a full phone ends with a plain message and no half-written file; the known
limits entry for git is updated.
