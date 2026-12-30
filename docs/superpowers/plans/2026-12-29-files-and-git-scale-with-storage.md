# Files and git scale with storage: design and plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** File size, push size, repository size and history length are limited by the phone's storage and memory, not by
fixed numbers.

**Architecture:** Files are read and written through handles, a piece at a time. `fetch` sends a body from a stream. The
git extension walks trees, index and work tree side by side, and keeps its pack tables in files. Four parts, each its
own PR, in this order; a later one may slip to the next release.

**Tech stack:** Rust (`std::fs`, `reqwest` 0.13.5, whose `stream` feature is already on), Kotlin (Storage Access
Framework), TypeScript, isomorphic-git 1.46.0.

**Spec:** `../specs/2026-12-29-files-in-pieces.md`, `../specs/2026-12-29-limits-from-the-environment.md`, tickets
pid-ruzu (A), pid-neg4 (B), pid-pqqz and pid-nz33 (C), pid-859d (D).

**Not here:** new surface for `pidroid:bytes` (2.7.0).

**Approved with changes, 2026-12-29,** by a fresh reviewer, the software architect and the product manager. Their
changes are in the text below; section 8 lists them.

## 1. What was found

### Upstream (2026-12-29)

| Upstream | Finding | Consequence |
|---|---|---|
| Pi Durable 1.12.0, pinned and latest, `dist/env/index.d.ts` | `FileSystem.openBinaryReader` reads by offset. For writing there are only `writeFile`, `appendFile` and `truncateFile`: no write at an offset, no write handle | Reading uses upstream's. A write handle is ours |
| Node `fs.promises`, [`FileHandle`](https://nodejs.org/docs/latest/api/fs.html#class-filehandle) | `read(buffer, offset, length, position)` gives `{bytesRead, buffer}`, `write(…)` gives `{bytesWritten, buffer}`; `position` null means the current one | `envFs` takes these names and results (OD-39) |
| Fetch standard (`whatwg/fetch`, `fetch.bs`) | `RequestInit.duplex` has the one value `"half"`. A body from a stream has no source, so a 307 or 308 after it is a network error | `fetch` follows both. No replay is built |
| isomorphic-git 1.47.1, latest (1.46.0 pinned) | Adds protocol version 2 for refs. Nothing for streamed packs, large indexes or status. All 13 places we patch are still there once | No update here. Version 2 helps pid-tbu4 (2.7.0) |
| git, `http.postBuffer` and `receive.keepAlive` | git itself sends a large push chunked. A server that is unpacking sends a keepalive every 5 s by default | A streamed push is ordinary. 60 s of silence stays a fair limit |

The Fetch standard's own site is blocked here; its source repository was read instead.

### Measured (desktop, 4 cores, optimised QuickJS through rquickjs 0.15; throwaway code)

| Question | Result |
|---|---|
| C: one folder of 100,000 files as one listing | 12.8 MB of JSON; parse 139 ms, one sort 133 ms, process peak 75 MiB. 10,000: 14 ms and 8 ms. So wide folders do not need a new listing call |
| C: index and work tree side by side | Not measured again: 2.5.0's `add .` does this at 500,000 files in 26 s, 87 MiB. `HEAD`'s trees are a third stream |
| D: objects in Linux's full history | 12,229,502, as GitHub reports. Today's tables would take about 570 MiB |
| D: the tables in files, for that many objects | 105 s in all, process peak 56 MiB, 934 MB of temporary files, longest sort 79 ms. With bases spread over the whole pack: 115 s and 433,000 reads and writes |
| D: base distance in git/git's full pack (427,041 objects) | Median 63 objects, but a tenth of the bases are over 112,000 objects away |
| D: pack bytes read to resolve git/git (332 MB pack), replayed | 18.3 GB with today's 256 KiB pages; 1.4 GB with 16 KiB pages and the same 8 MiB of cache |
| B: a set of 1,000,000 object ids in the heap | about 200 MiB |

For D the relation of deltas to bases was git/git's, repeated or stretched to Linux's size. File calls were synchronous
and nothing was inflated. So the tables are not the risk. **Time is:** 2.5.0's spike indexed git/git at about 115 µs an
object, so Linux would take 25 to 30 minutes on a desktop after the download, and longer on a phone. This is an
extrapolation.

## 2. Design

**Commitments that apply:** OD-13 (every check stays in Rust), OD-35 (git uses public modules only), OD-39, OD-40,
OD-34 (nothing here needs a network but git's own remotes), OD-8.

### A. Files in pieces (pid-ruzu)

- **A write handle in Rust, for disk mounts and `/shared` alike.** The spec asked for a new operation only for
  `/shared`. A disk mount needs it too: `writeFile` in pieces to a temporary name would ask the user again whenever the
  permission is for exactly one path. A handle is opened under one authorization for the path the user sees.
- **Permissions follow the flag, and no verb implies another.** `r+` needs `read` and `write`; `w`, `wx` and `a` need
  only `write`, and a read of them is `EBADF`, as in Node. A handle's reads and writes check the verb they use again,
  without asking, so a handle does not outlive a "Once" approval. The commit of a staged file resolves the path,
  refuses symbolic links and checks `write` once more, since minutes can have passed.
- **One free-storage reserve, in the core's file layer.** `DiskSpace::claim(path, bytes)` in `disk_space.rs` refuses, as
  a full disk does, a write that would leave less than `RESERVE_BYTES`. Bytes that others are writing at that moment
  count as gone. `vfs_write`, `vfs_writer_write`, staging, and the copy of a stream that cannot seek all pass it
  (`vfs_truncate` does not: growing a file with it leaves a hole, which takes no storage until it is written). git's packs, indexes and temporary files are written with these calls, so they need
  nothing of their own, and no feature has a number of its own. The package store (pid-u2z3) takes the same call in
  place of its 128 MiB. Section 4 has the number and what it is made of. Removing, renaming and shrinking never need it.
- **Two ways to write.** `replace` (used by `writeFile` over one piece) stages the content and puts it in place on
  commit, so a failure leaves the old file. The others (`r+`, `w`, `wx`, `a`) write in place on a disk mount, as Node
  does. Staging is a folder beside the mounts, on the same file system and in no listing; it is emptied at start. A
  staged file is synced before it is renamed into place: without that a power cut can leave an empty file.
- **`/shared`** always stages, then copies to the document on close.
  - Reading takes a file descriptor from the provider. One that cannot seek is copied to the staging folder first. The
    64 MiB budget for `/shared` readers goes, since they hold no bytes.
  - Before replacing a document, free space is checked on a descriptor opened without truncating; opening with `"wt"`
    truncates at once. A cloud provider's descriptor can be a pipe, and then free space is unknown: the copy goes on. A
    new document that fails is removed.
  - SAF cannot replace atomically, so once a document is being overwritten the staged file is the only whole copy. If
    the copy fails or the app is killed then, the staged file is moved to `/workspace/recovered/`, and the message
    names it. A kill is found at the next start by a mark beside the staged file, made just before the overwriting
    begins.
- **What a failure leaves.** `writeFile` over one piece, a clone and a receive leave nothing half-written. A `writeFile`
  of one piece writes in place as today, once its room is claimed. A `w`, `r+` or `a` handle on a disk mount leaves
  what was written up to then, as in Node. A `/shared` replacement leaves the kept copy above.
- **`readFile`** allocates once and fills in 4 MiB pieces. First it asks the engine whether the heap has room (the probe
  `heap_at_cap` already uses), so a file that is too large is an error and not a restart: "`<path>` is 900 MB, more
  than fits in memory. Read it in parts." The probe asks for all the call needs, for `"utf8"` the string as well (up to
  twice the bytes), and leaves an eighth of the heap for the rest of the runtime. It allocates in the same step, so two
  reads cannot both pass it.
- **Open handles** have their own count: 16 for each extension, 64 in all, past that `EMFILE`. They do not wait for a
  turn as reads do: an extension that holds 16 and opens another would wait for itself.

### B. Push of any size (pid-neg4)

- **Split with A:** A changes only the file layer and git in `/shared`. "git pushes a file over 32 MB" is B's; "git
  checks out a file over 32 MB" is C's, whose own checkout writes from a stream.
- **`fetch` with a `ReadableStream` body and `duplex: "half"`** sends it as it is read. One chunk of at most 1 MiB waits
  at a time, so the reader follows the network. Without `duplex` a stream is still read whole first, as today: the
  standard throws there, which would break installed extensions. The guide teaches the standard form with
  `duplex: "half"`, and says that a stream without it is accepted, that this is a deviation, and that it is held in
  memory. The error for one that does not fit in memory names `duplex: "half"`.
- **Checks in Rust stay the same:**
  - Nothing is read from the stream until the hop is authorized.
  - The body is searched for secret placeholders as it passes, with an overlap between chunks. One that is found ends
    the request. What was sent by then holds no secret, since values are only put in headers. The message says that the
    server may have acted on what it got.
  - A hop whose body must be read before it goes (an MCP server's address, Anytype) refuses a streamed body.
  - The model budget and the audit count the bytes as they go.
- **The timeout is for silence.** The 60 s restart whenever the connection takes another piece of the body, and run from
  the last one until the headers. Whole bodies are handed over in 64 KiB pieces, so they gain the same.
- **git** makes the pack as it is sent. `_push` spreads the pack into an array, so the hook returns one item that
  `http.ts` opens. It can be opened again for the second try without a token. A small push no longer waits for the large
  job. One over a number of objects still does, since its ids are in the heap beside a clone's tables; B3 measures the
  number. The job is not held while an approval waits (pid-y3kq).

### C. Whole-tree commands at any size (pid-pqqz, pid-nz33)

- **`walk.ts`** goes through up to three commits' trees, the index and the work tree together, in the order of the
  index. It holds one path, and the folders it is in.
- **The walk takes over the checks that the refusals gave,** on every tree and before anything changes: `checkName`
  (`..`, `.git`, slashes), names storage cannot have, paths of at most 4,096 bytes, and `ordered`, because a walk side
  by side misses a conflict when one tree is out of order or has a name twice. A tree that repeats a small folder can
  stand for a billion files: the first pass ends once the files it counted could not fit in free storage at one block
  each. Stop works in it. Lists of conflicts and of merge conflicts keep a count and the first 100.
- **`statusMatrix`**, `listFiles`, `resetIndex` and `abortMerge` are written on it. **Status lists only the files that
  changed, always,** and says how many were checked. A list too long for one result comes in pages: the result says how
  many there are in all and how to ask for the next. It is never cut without saying so.
- **`checkout`** goes through the walk three times. The first pass finds conflicts and counts, and changes nothing.
  The second removes, and the third writes files from `ObjectStore.stream` and the new index as a stream.
  isomorphic-git then moves `HEAD` (`noCheckout: true`). Just before a file is removed or overwritten, its size and
  time are compared with what the first pass saw, and the command stops if they differ: that pass can take minutes,
  and the user may have edited it.
- **A checkout that stops half way can be run again.** `HEAD` and the index are the old ones and some files are new. The
  same command accepts files that already equal the target, and finishes. A large file is written with `replace`, so a
  kill never leaves half of one that then counts as the user's change.
- **`pull` and `fastForward`** become fetch, first pass, checkout, and **move the branch last**. Moved first, a stop
  would leave the pulled work looking undone, and the next commit would undo it. Today a conflict is found after the
  branch has moved.
- **`merge` and `cherryPick`** follow the same order: files, then the index, then the commit and the branch. A stop
  before the commit leaves a merge to finish or abort, as git does. They keep isomorphic-git's refs, bases and commit.
  Its `mergeTree`, and the loading of the index around it, go to our hook, which skips a folder when two of its three
  sides are equal. Text is merged by isomorphic-git's `mergeBlobs`, up to a limit on lines and on lines that match in
  many places. Memory follows those and not bytes: three versions of 4,000 shuffled lines, 31 KB each, ran a 256 MiB
  heap out of memory in Node. C3 measures the limit in QuickJS. A file past it is a conflict, as a binary one is: the
  merge goes on and the user picks a side.
- **What stays isomorphic-git's, with today's refusals.** Each refuses a repository with more than 10,000 files, 3,000
  entries in one folder or 2.5 MB of index, before anything changes:
  - `stash`, whenever the agent calls it (saving work aside, or bringing it back). 2.7.0, own ticket.
  - `updateIndex`, git's low-level way to put one path in the index. An agent meets it only by calling it by name; `add`
    and `remove` do the ordinary work and have no such limit.
  - every whole-tree command in a repository whose git settings have `core.autocrlf`, which makes git rewrite line
    endings. A clone made by PiDroid does not set it. A user meets it with a repository copied from a Windows computer
    with its `.git` folder, or by setting it.

### D. Any length of history (pid-859d)

- **`table.ts`**: a column of numbers or ids in a file, with a cache of 16 KiB pages. A column that fits its cache never
  touches storage, so there is one path for small and large packs.
- **`receive.ts`** keeps its method. Offset, type, CRC, base, id and the delta tree become columns. A base's number is
  found with the first offset of each page, held in memory (6,000 for Linux).
- **The index is sorted in 256 parts** by the first byte of the id, each in memory. Deltas that name their base by id
  are sorted the same way.
- **The pack is read in 16 KiB pages** while deltas are resolved.
- **The whole history of a large repository is allowed,** however long it takes. Every phase (receiving, unpacking,
  sorting, checking out) shows a count that moves, and Stop works in every one and leaves nothing behind. Other
  conversations stay usable. The tool description tells the assistant that a clone with `depth: 1` is much faster and is
  enough unless the history is needed. A clone cannot resume: if Android ends the app after an hour, it starts again
  from nothing.
- The columns need writes at an offset, so D needs A's `FileHandle`.
- **As built (2026-12-30).** Two tables and not eight, since what is used together is then one page: entries (offset, CRC,
  base, id: 36 bytes a row) and links (first child, next child, counts: 16 bytes). Rows are sorted whole and not their
  numbers, because a lookup of each row afterwards would be a read each: the index, the deltas that name their base by
  id, and what is found for them all use `sortRows`. A part that does not fit in memory is split by the next byte, and
  rows that are all alike are copied. The pack is read in 32 KiB pages with 16 MiB of cache: a read costs about 0.3 ms
  whatever its size, and git/git takes 59,000 with these, and 82,000 with 16 KiB and 8 MiB. Making the tree is a phase
  of its own ("Sorting"). Files of a running job are kept when another looks for old temporary ones, because the pack
  is not written to for as long as it is unpacked. `clone` takes `depth: 0` for the whole history: it had no way to ask.
- **Measured (2026-12-30,** desktop, 4 cores, release build without LTO, a loopback server, the real packs from GitHub).
  Linux, 12,226,791 objects of which 9,900,562 deltas, 6.8 GB: 3,230 s with the checkout of its files (receiving 7 min,
  linking 4, unpacking 39, index 3, checkout 1), process peak 168 MiB, 7.6 GB of storage at most while unpacking. A
  second run with 32 MiB of pack cache took 3,673 s and 201 MiB; its index was the one git makes, byte for byte, and
  `fsck --connectivity-only`, `log` (0.3 s) and `status` (31 s) passed. git/git, 427,041 objects: 75 to 81 s and 85 MiB.
  In a test build git/git took 175 s, and 160 s on `main`; that was before the larger pages, which saved 6 s of 81 in
  a release build. Of git/git's unpacking a third was reading the pack and a third applying deltas in JavaScript.
  Nothing here was extrapolated. A phone was not measured.

## 3. New surface

| New | Nearest existing mechanism | Why it is not reused |
|---|---|---|
| `envFs(…).promises.open(path, flags)` with `r`, `r+`, `w`, `wx`, `a`, giving `FileHandle`: `read`, `write`, `stat`, `close` (public, `pidroid:files`) | `api.env.openBinaryReader`; `appendFile` | One only reads; the other cannot write at an offset or on `/shared`, and asks for permission at each call. Web's `FileSystemFileHandle` was considered: this area already has Node's shape |
| Host functions `vfs_open_writer {path, flag, call}`, `vfs_writer_write {id, offset}` with a buffer, `vfs_writer_close {id, commit}` | `vfs_write` with `append`; the reader handles | It carries a whole file or an addition. Writers join the readers' handle table, and `vfs_reader_info` and `vfs_reader_read` serve both |
| `fetch`: `duplex: "half"` with a stream body; `Request.duplex` (public, the standard's) | a whole body | It is one message of at most 32 MiB |
| Host function `fetch_write {requestId, done}` with a buffer; `body: {stream: true}` in `fetch_open` | `fetch_read`, the same for answers | It goes the other way |

`INTERFACE_VERSION` goes up by one in A and in B. C and D add none. No permission, grant kind, manifest key or stored
format changes: packs and indexes stay git's. Inside the core only: a heap probe for `readFile`, and two calls to
Android (open a document's descriptor; prepare a document and copy a staged file into it).

**Removed:** 32 MiB for `readFile`, `writeFile` and `/shared` reads; 64 MiB for all `/shared` readers; 32 MiB for a
request body; the 60 s for a whole upload.

## 4. Limits that remain

Each of these is PiDroid's own unless the row says otherwise, and its message says so. Each names its resource and its
measurement, and has a ticket under the epic pid-4lgq. **A PR that adds, changes or removes a row copies it into
`docs/superpowers/references/2026-12-29-limits-audit.md`** in the same PR.

| Limit | Resource | Measurement or reason | Ticket |
|---|---|---|---|
| 128 MiB of storage left free by every write of files (`RESERVE_BYTES`) | the storage PiDroid's own databases and next start need | Measured on 2026-12-29 (desktop, tmpfs): a first start, which an update repeats, writes 48 MiB; one commit of the largest message (32 MiB) takes 64 MiB, in the log and then in the database; the logs of the four other databases may each reach 4 MiB. 48 + 64 + 16 = 128 | pid-1vqn |
| 32 MiB for one message, 1 MiB for one chunk of a body | memory of one call | A piece size. No total is limited | pid-7ej0 |
| `readFile` of a whole file | the 256 MiB heap | Asked of the engine at the time. A handle has no limit | pid-7ej0, pid-tvw6 |
| `writeFile` over 32 MiB, and any file in `/shared` | storage, twice the file for a moment | The price of leaving the old file whole | pid-7ej0 |
| 16 open handles an extension, 64 in all | the 256 handles all file work shares | With 64 reads for extensions and 64 for the core: 192 | pid-7ej0 |
| 32 MiB for a file that `edit` changes | the 256 MiB heap | As before 2.6.0, when `readTextFile` had it. The tool holds the text whole several times and once in lines; not measured yet | pid-it8j |
| 32 MiB for a file that isomorphic-git is given | the 256 MiB heap | As before 2.6.0, when `readFile` had it. It holds a file at least twice, to hash it, and reads many at once. The message says "this git command". C takes `status`, `checkout`, `pull` and `merge` off it | pid-pqqz |
| 60 s of silence from a server | time without progress | A guard. git servers send a keepalive every 5 s | pid-7ej0 |
| 500,000 objects in one push | heap | About 100 MiB of ids (section 1). The message names objects, not "32 MB". Next step: D's columns | pid-chcu |
| 32 MiB for a pack that `packObjects` gives as its result | the 256 MiB heap | A result is held whole. With `write: true` the pack goes to a file of any size | pid-neg4 |
| About 250,000 files directly in one folder | one message | 128 bytes a file in a listing (section 1). Next step: `vfs_list` in pages, as upstream's `openDirReader` allows | pid-qaov |
| `stash`: 10,000 files, 3,000 in a folder, 2.5 MB of index | heap, CPU slice | 2.5.0's measurements. The message names the command | pid-ncm5 |
| `updateIndex`, and `core.autocrlf` repositories: the same | heap, CPU slice | The same | pid-9szg |
| Merging a text file both sides changed: lines, and lines that match in many places | heap | C3 measures it in QuickJS (section 2, C). Past it the file is a conflict, not a refusal | pid-w1qd |
| Clone's checkout: 1,000,000 files, 32 MiB of names | heap | About 80 bytes a file. Next step: C's walk in place of its tables | pid-zpas |
| One object from a delta: 2 GiB | storage and CPU, against a hostile pack | 1 KB can ask for any size. git makes no deltas for files over 512 MB. For all of the temporary files together the storage reserve is the limit | pid-7ej0 |
| 2,147,483,647 objects in one pack | the tables number objects in 32 bits | Not reachable in practice: Linux, with 12,226,791, is 180 times smaller, and so many would take over 140 GB of tables. git's own index ends at 4,294,967,295. Below it, storage and time are the limits: about 70 bytes an object of temporary files, with 128 MiB of memory at most for a pack of any size | none |
| GitHub: 100 MB for a file, 2 GB for a push | GitHub's, and the message says so | Not ours | none |


## 5. Other 2.6.0 work on the same files

From the tickets, not from their branches.

| Ticket | Files | With |
|---|---|---|
| pid-96gc (in progress) | `vfs/grep.rs`, `fs-search/index.ts`; its `/shared` search uses `shared::read` | A1. It should land first; A1 then gives it a file |
| pid-7l5s (in progress) | `Attachments.kt`, `ui/attachments.rs`, `core/attachments/index.ts` | A: none, but it reads attachments through `vfs-env.ts` |
| pid-u9h8 | `pidroid/files.ts`, `extensions.md` | A2 |
| pid-g4yv | `shims/globals.js`, `natives.rs` | A2, B2 |
| pid-u2z3, pid-8far | `egress/mod.rs` | B1 |
| pid-m75h | isomorphic-git's version and patches in `build-config.json` | C3 |
| pid-c4ex | `git/trees.ts` (conflict list), `git/checkout.ts` | C |

pid-9yue, pid-vx0r, pid-qabj, pid-9r3c and pid-ln4k share no file that the tickets name.

## 6. Tasks

Agent time, reviews not included. Estimates, from 2.5.0's git work, where 1,400 lines took 1.5 hours.

| Task | Needs | Estimate |
|---|---|---|
| A1. Write handles, and `/shared` by descriptor | pid-96gc merged | 60 min |
| A2. `FileHandle`, `readFile` and `writeFile` | A1 | 40 min |
| A3. git in `/shared`, docs, emulator | A2 | 50 min |
| B1. Streamed bodies and the silence timeout in egress | none | 60 min |
| B2. `fetch` with a stream | B1 | 30 min |
| B3. Push, against GitHub and an emulator | B2 | 60 min |
| C1. The walk; `statusMatrix`, `listFiles`, `resetIndex` | none | 70 min |
| C2. `checkout`, `pull`, `fastForward` | C1 | 90 min |
| C3. `merge`, `cherryPick`, `abortMerge` | C2 | 80 min |
| C4. Refusals out, limits measured, docs, emulator | C3 | 50 min |
| D1. Columns and the sort | A2 | 50 min |
| D2. Receive on columns | D1 | 90 min |
| D3. Linux's full history | D2 | 40 min, and 1 to 2 hours of machine time |

A 2.5 h, B 2.5 h, C 4.8 h, D 3 to 5 h: about 13 to 15 hours. B and C1 can run beside A. **If C slips,** a file over
32 MB still clones but does not check out later, and pid-ruzu's line for that moves with C.

## Global Constraints

- The git extension imports only the public import map, isomorphic-git and its own folder (OD-35).
- Every loop checks `Pace` at least every 4,096 items or 256 KiB.
- No size or count that a server or file states is trusted for an allocation.
- A refusal comes before any change to the repository.
- Every write passes the core's one storage reserve. No feature keeps a number of its own for free space.
- Full storage: the message ends with `your phone's storage is full`. What stays then is what section 2 says for each.
- git removes its own old temporary files at the next receive, also those a repository in `/shared` left in
  `/workspace/.tmp`.
- C and D tests end with real git: `fsck --strict` and `status --porcelain`. Rust tests of them use the 500 ms slice.
- After `npm run build`, run `pidroid-prefill` before Rust tests that count base builds.
- Each PR runs `scripts/pr-checks.sh`, lists section 3 under "New surface", updates `known-limits.md`, and copies the
  rows of section 4 it changes into the limits audit.
- After C and again after D, the hostile packs of `git-attacks.mjs` run, with a repeated folder, an unordered tree and a
  folder swapped for a file added.

## Review Focus

1. **A "Once" permission for one file, and a 100 MB `writeFile` to it:** one card, and the file is complete (A1).
2. **Stop, or the app killed, in the middle of a large write or a checkout:** the old file, index and branch are whole,
   staging is empty after a start, and the same command run again finishes (A1, C2).
3. **A checkout over a file the user changed, among 100,000:** refused with its name, and nothing moved (C2).
4. **A slow upload that never pauses for 60 s but takes 10 minutes:** it finishes (B1).
5. **A `/shared` file whose replacement fails half way:** its whole content is in `/workspace/recovered/`, and the
   message says so (A1).
6. **A folder replaced by a file of the same name between branches, and the reverse:** both switches work (C2).

---

### Task A1: Write handles, and `/shared` by descriptor

**Files:** Create `core/pidroid-core/src/vfs/writers.rs`. Modify `disk_space.rs`,
`vfs/{mod,readers,shared,ops,grep}.rs`, `jni/bridge.rs`, `ui/android/app/src/main/java/app/pidroid/shared/SafFs.kt`
and the host bridge beside it. Test `core/pidroid-core/tests/vfs.rs`.

**Interfaces:** Produces the three host functions of section 3; `flag` is `r+|w|wx|a|replace`. In Rust, `SharedFs`:

```rust
/// The document, open for reading. It may be a pipe; the VFS copies one that cannot seek to its staging folder.
fn open(&self, tree: &str, rel: &[&str]) -> Result<File, FsError>;
/// Finds the document that `fill` will overwrite, or creates it empty. Loses nothing of one that exists.
fn prepare(&self, tree: &str, rel: &[&str]) -> Result<Prepared, FsError>;
/// Replaces the content of the prepared document with all of `from`.
fn fill(&self, tree: &str, rel: &[&str], from: &File) -> Result<(), FsError>;
/// `space`: free and total bytes where the document is, unless the provider's descriptor does not tell.
pub struct Prepared { pub created: bool, pub size: u64, pub space: Option<Space> }
```

and in `disk_space.rs`:

```rust
/// Room for `bytes` more on the file system of `path`, counted as used until the claim is dropped. `StorageFull` when
/// that would leave less than `RESERVE_BYTES`. Free space that cannot be read is not full.
pub fn claim(&self, path: &Path, bytes: u64) -> io::Result<Claim>;
```

`SharedFs::read` and `write` go; `vfs_write` on `/shared` stages and publishes.

- [ ] Failing tests:

```rust
a_large_replace_asks_once_and_keeps_the_old_file_until_commit // 40 MiB in 5 writes; grant on the exact path; one card
a_replace_closed_without_commit_changes_nothing              // staging is empty after
staging_is_emptied_at_start
a_writer_ends_with_its_permission                            // Once lease over: write is permission_denied, no card
flags_follow_node                                            // wx on a file: EEXIST; r+ on none: not_found; a appends
writes_at_an_offset_are_read_back_through_the_same_handle    // r+, which needs read and write
a_write_only_handle_does_not_read                            // and r+ without permission to read is refused
a_commit_checks_the_path_again                               // a link put there meanwhile; a permission that ended
writes_keep_the_storage_reserve                              // vfs_write, a handle, staging; two at once count together
a_failed_shared_replacement_keeps_the_new_content            // and one that was cut off by a kill, at the next start
shared_reads_a_40_mib_file_by_offset                         // and one from a provider that cannot seek
shared_write_is_published_on_close
shared_full_storage_keeps_the_old_document                   // and removes a new one
a_runtime_that_ends_closes_its_writers                       // staged content is discarded
```

- [ ] Run `cargo nextest run -p pidroid-core --test vfs`. Expected: FAIL. Implement. Expected: PASS.
- [ ] Commit `Write files through handles, and open /shared files by descriptor (pid-ruzu)`.

### Task A2: `FileHandle`, `readFile` and `writeFile`

**Files:** Modify `runtime-js/src/{vfs-env,iso-fs,interface-version}.ts`, `src/pidroid/{files,modules.d}.ts`,
`core/runtime/src/shims/natives.rs`, `runtime-js/agent-docs/docs/extensions.md`. Test `runtime-js/test/git-fs.test.mjs`,
`core/pidroid-core/tests/env_conformance.rs`.

**Interfaces:** Produces, for A3 and D1:

```ts
interface FileHandle {
  read(buffer: Uint8Array, offset?: number, length?: number, position?: number | null): Promise<{ bytesRead: number; buffer: Uint8Array }>;
  write(buffer: Uint8Array, offset?: number, length?: number, position?: number | null): Promise<{ bytesWritten: number; buffer: Uint8Array }>;
  stat(): Promise<Stats>;
  close(): Promise<void>;
}
open(path: string, flags?: "r" | "r+" | "w" | "wx" | "a"): Promise<FileHandle>; // default "r"
```

Over an environment that is not PiDroid's (a test's), a handle writes only at its end, through `writeFile` and
`appendFile`; elsewhere it rejects with `ENOTSUP`. `test/git-harness.mjs` gets a real writer.

- [ ] Failing tests: `a_40_mib_file_is_read_written_and_copied` (disk mount and `/shared`), `a_handle_matches_node`
  (the same calls on Node's `fs.promises.open` give the same results and codes),
  `the_seventeenth_open_handle_is_EMFILE`, `a_collected_handle_is_closed`,
  `readFile_of_a_file_larger_than_the_heap_rejects_and_the_runtime_goes_on` (300 MiB, bytes and `"utf8"`; 100 MiB as
  `"utf8"`; two reads at once that do not fit together; then a handle reads it).
- [ ] Run `npm test` and `cargo nextest run -p pidroid-core --test env_conformance`. FAIL, implement, PASS.
- [ ] Document `open` in `extensions.md` and drop "at most 32 MiB". Copy A's rows of section 4 into the audit. Commit
  `Add Node's FileHandle to envFs (pid-ruzu)`.

### Task A3: git in `/shared`, docs, emulator

**Files:** Modify `runtime-js/src/builtins/git/{files,git-index,objects,receive,add}.ts`,
`docs/release/known-limits.md`.

`Output` writes through a handle everywhere. In `/shared` a pack, whose name is known only at its end, is made in a
temporary file on disk (`env.createTempFile`) and copied. The next receive removes those a kill left. A changed file
over 32 MiB makes `status` answer "modified".

- [ ] Failing tests: `a_repository_with_a_60_mb_pack_in_shared` (clone, add, commit, fetch),
  `status_of_a_changed_40_mb_file`. FAIL, implement, PASS.
- [ ] Emulator, on a real picked folder: copy a 100 MB file to and from it; then fill the phone and copy again.
  Expected: the storage message, and the old file whole. Commit, PR, architect's yes on the surface.

### Task B1: Streamed bodies and the silence timeout in egress

**Files:** Create `core/pidroid-core/src/egress/upload.rs`. Modify `egress/{mod,secrets}.rs`. Test the egress tests
beside the existing ones.

**Interfaces:** Produces `fetch_open` with `body: {"stream": true}` and
`fetch_write {requestId, done} + buffer -> {open: bool}`. It settles when the connection has taken the chunk; `open` is
`false` once the request has ended. A channel of one chunk feeds `reqwest::Body::wrap_stream`.

- [ ] Failing tests:

```rust
a_100_mb_body_is_sent_within_4_mib_of_memory
nothing_is_taken_before_the_hop_is_allowed        // and Deny ends fetch_write with open: false
a_slow_upload_outlives_the_header_timeout         // timeout 300 ms, a chunk each 100 ms for 2 s; also a whole body
an_upload_that_stalls_times_out                   // the server stops reading
silence_after_the_body_times_out
a_placeholder_across_two_chunks_ends_the_request  // PlaceholderMisuse, audited
a_307_after_a_streamed_body_is_a_network_error    // 303 goes on as GET
an_mcp_address_refuses_a_streamed_body
the_budget_and_the_audit_count_streamed_bytes
an_answer_before_the_body_ends_stops_the_upload   // 401: fetch_write gives open: false
```

- [ ] FAIL, implement, PASS. Commit `Send request bodies from a stream, and time out on silence (pid-neg4)`.

### Task B2: `fetch` with a stream

**Files:** Modify `core/runtime/src/shims/globals.js`, `runtime-js/src/interface-version.ts`, `extensions.md`. Test
`core/pidroid-core/tests/shims.rs`.

- [ ] Failing tests: `a_stream_is_read_only_as_fast_as_it_is_sent` (at most two chunks ahead), `duplex_full_throws`
  (TypeError), `a_stream_without_duplex_is_sent_whole`, `one_that_does_not_fit_in_memory_names_duplex_half`,
  `an_error_in_the_stream_aborts_the_request`,
  `abort_cancels_the_stream`, `a_4_mib_chunk_is_split`. FAIL, implement, PASS. Commit.

### Task B3: Push

**Files:** Modify `runtime-js/src/builtins/git/{pack-write,http,trees,index}.ts`, `known-limits.md`. Test
`runtime-js/test/git-push.test.mjs`, `core/pidroid-core/tests/git_tool.rs`.

**Interfaces:** `pack(store, oids, pace, report): () => AsyncGenerator<Uint8Array>`. `GitHttpRequest.body` may hold such
a function among its arrays; `http.ts` opens it for each try. A body without one is sent whole, as today. `packObjects`
writes the same stream to its file.

- [ ] Failing tests: `a_100_mb_file_is_pushed` (random bytes; Rust, 500 ms slice; runtime's peak under 128 MiB),
  `a_push_without_a_token_opens_the_pack_again`, `stop_ends_a_push`, `over_500_000_objects_names_objects`,
  `packObjects_over_32_mb`, `a_clone_and_a_large_push_at_once`. FAIL, implement, PASS.
- [ ] Real check: push a 90 MB file to a scratch GitHub repository, and one at 2 Mbit/s. Emulator: the same through the
  mock GitHub tunnel. If no token that can push is at hand, use the mock and say so. PR, architect's yes.

### Task C1: The walk; `statusMatrix`, `listFiles`, `resetIndex`

**Files:** Create `runtime-js/src/builtins/git/{walk,status}.ts`, `test/git-status.test.mjs`. Modify `add.ts` (its
folder listing moves to `walk.ts`), `index.ts`.

**Interfaces:** Produces, for C2 and C3:

```ts
interface At {
  path: Uint8Array;                                   // a folder's ends in a slash
  trees: ({ mode: number; oid: string } | undefined)[]; // one for each root
  index?: IndexReader;                                // at this path; stages of a conflict come one by one
  work?: FileInfo;
}
/** `visit` gives `false` for a folder not to go into. */
function walk(repo: Repo, sources: { roots: (string | undefined)[]; index: boolean; work: boolean; filepaths?: string[] },
  visit: (at: At) => Promise<boolean | void> | boolean | void): Promise<void>;
```

- [ ] Failing tests: `the_matrix_is_isomorphic_gits` (every one of its rows, on the repository of `add_matches_git`,
  with `ref`, `filepaths` and `ignored`; compared before the unchanged rows are left out), `hostile_trees_are_refused`,
  `a_repeated_folder_ends_the_walk`, `status_lists_only_changes_and_the_count`, `a_long_status_has_pages`,
  `an_unchanged_file_is_not_read`, `a_touched_file_is_read_once` (the index gets its new time),
  `listFiles_and_resetIndex_match`. In Rust, `status_of_100_000_files`, 20 to a folder and all in one, 500 ms slice.
- [ ] FAIL, implement, PASS. Commit `Check the status of a repository of any size (pid-pqqz)`.

### Task C2: `checkout`, `pull`, `fastForward`

**Files:** Create `runtime-js/src/builtins/git/switch.ts`, `test/git-switch.test.mjs`. Modify `index.ts`, `checkout.ts`.

**Interfaces:** Produces `plan(repo, to, options): Promise<{ conflicts: string[]; entries: number; changes: number }>`
and `apply(repo, to, planned, options, report): Promise<void>`, with `options: { force?: boolean; filepaths?: string[]
}`. The cases are those of isomorphic-git's `analyze`. A folder that is not empty stays. With no index and an empty
work tree, `checkoutNew` runs.

- [ ] Failing tests: `every_case_of_analyze_matches`, `a_folder_becomes_a_file_and_back`,
  `a_changed_file_is_named_and_nothing_moves` (also for `pull`: the branch stays), `force_replaces_it`,
  `an_untracked_file_in_the_way`, `a_40_mb_file_is_checked_out`, `stop_leaves_index_and_head`,
  `stopped_or_full_then_run_again_finishes` (in the second and the third pass, for `checkout`, `pull` and
  `fastForward`), `a_file_edited_during_the_first_pass_stops_it`,
  `a_new_branch_from_a_remote_one`. In Rust, `switch_and_pull_100_000_files`, both shapes, 500 ms slice.
- [ ] FAIL, implement, PASS. Commit `Switch branches and pull in a repository of any size (pid-pqqz)`.

### Task C3: `merge`, `cherryPick`, `abortMerge`

**Files:** Create `runtime-js/src/builtins/git/merge.ts`, `test/git-merge.test.mjs`. Modify `index.ts`, `git-index.ts`
(`Entries.add` takes a stage), `runtime-js/build-config.json`: the `merging` patch gives way to one at each
`GitIndexManager.acquire` around `mergeTree`, in `_merge` and `_cherryPick`.

**Interfaces:** The hook is
`mergeTree(args, mergeBlobs): Promise<string | MergeConflictError>`; `args` are those isomorphic-git's takes.

- [ ] Failing tests: `merges_match_isomorphic_gits` (each case of its `mergeTree`; the same tree id, conflict lists and
  index stages), `an_unchanged_folder_is_not_read`, `a_text_past_the_limit_is_a_conflict`, `abort_after_a_conflict`,
  `cherry_pick_a_change`. In Rust, `merge_and_abort_100_000_files`: `abortMerge` within 30 s (113 s at 9,900 files
  today).
- [ ] FAIL, implement, PASS. Commit `Merge in a repository of any size (pid-pqqz)`.

### Task C4: Refusals out, limits measured, docs, emulator

- [ ] Keep `checkIndex` and `checkTree` only for what section 2 leaves to isomorphic-git, and name the command in their
  messages. Delete `checkFiles`, and `needsIndexFirst` where nothing uses it.
- [ ] Measure one folder of 200,000 and 300,000 files. The second is refused with a plain message, not a restart.
- [ ] Release tests, `#[ignore]`: all commands at 500,000 files.
- [ ] Emulator: clone Linux at depth 1; status, switch, change, switch back, pull.
- [ ] Tool description, `known-limits.md`, tickets for section 4's next steps. PR.

### Task D1: Columns and the sort

**Files:** Create `runtime-js/src/builtins/git/table.ts`, `test/git-table.test.mjs`. Modify `sort.ts`.

**Interfaces:**

```ts
class Column {
  /** `width` bytes a row, `cache` bytes in memory. The file is made when a page first leaves the cache. */
  constructor(files: { open(): Promise<FileHandle> }, width: number, cache: number);
  /** Bytes of row `i` in its page, valid until the next call on this column; a promise only when the page has to be read. */
  row(i: number, write: boolean): { b: Uint8Array; at: number } | Promise<{ b: Uint8Array; at: number }>;
  close(): Promise<void>;
}
/** Calls `each` with the rows in the order of their ids, a part at a time. */
function sortedById(ids: Column, n: number, pace: Pace, each: (rows: Uint32Array, ids: Uint8Array) => Promise<void>): Promise<void>;
```

The part is chosen by the id's first byte. A part over 1,000,000 rows, which only made-up ids give, is split by the
next. Rows whose ids are equal need no sorting, so splitting ends at the last byte: a sender can name one base in
every delta.

- [ ] Failing tests: `a_column_reads_back_what_was_written` (random rows, cache of 2 pages),
  `a_small_column_makes_no_file`, `two_columns_used_together`, `ids_come_in_order`, `ids_that_are_all_alike` (more than
  1,000,000 of them). FAIL, implement, PASS. Commit.

### Task D2: Receive on columns

**Files:** Modify `runtime-js/src/builtins/git/{receive,objects}.ts`. Test `git-receive.test.mjs`, `git_tool.rs`.

`Table`, `child`, `sibling`, `below`, `linkToWhole` and `writeIndex` use `Column` and `sortedById`. Columns share 52 MiB
of `RECEIVE_BUDGET`. Their files are `tmp_*` in `objects/pack`, so a later receive removes what a killed one left; for a
repository in `/shared` they are temporary files on disk. `MAX_PACK_OBJECTS` and its message go.

- [ ] All of `git-receive.test.mjs` passes unchanged. Failing tests: `an_index_made_through_files_is_gits` (caches of
  two pages, on every pack of the existing tests), `ref_deltas_through_files`, `full_storage_while_unpacking` (nothing
  stays). In Rust, `three_million_objects`: 500 ms slice, peak under 200 MiB, no gap over 100 ms between pauses.
- [ ] FAIL, implement, PASS. git/git's full clone is no slower than on `main`. Commit
  `Keep a pack's tables in files (pid-859d)`.

### Task D3: Linux's full history

- [ ] Desktop: clone torvalds/linux whole through the tool, about 9 GB of storage. Record the time of each phase, peak
  memory and temporary storage; `git fsck --connectivity-only`; then `log`, `checkout` of an old tag, and a commit.
- [ ] Emulator: the same if its storage allows; else git/git whole, then Linux until storage is full. Expected: the
  storage message, and no folder left.
- [ ] If it takes over an hour on the desktop, profile before merging. State the measured time in `known-limits.md`.
  Close pid-859d, and pid-zupe if a full fetch of `garyp/pidroid` works. PR.

## 7. Decisions

Confirmed by the architect and the reviewer:

1. One write handle for disk and `/shared`, where the spec had an operation for `/shared` only (section 2, A).
2. A stream body without `duplex` is still sent whole, where the standard throws.
3. Open handles past 16 fail with `EMFILE`; the spec had them wait with the reads.
4. `stash`, `updateIndex` and `core.autocrlf` keep their refusals in 2.6.0.

By the product manager:

1. Status lists only changed files as the general rule, says how many were checked, and pages when it is long.
2. The whole history of any repository is allowed, with a count that moves, Stop in every phase leaving nothing behind,
   and other conversations usable. The tool description tells the assistant that a shallow clone is much faster.
3. Every remaining limit names its resource and measurement, says it is PiDroid's own, and has a ticket under pid-4lgq.
   `stash` is for 2.7.0.

## 8. What the review changed

| From | Change | Where |
|---|---|---|
| Reviewer 1 | The branch moves last in `pull` and `fastForward`; a stopped run can be repeated | 2.C, C2 |
| Reviewer 2 | A failed `/shared` replacement keeps the staged copy; free space before truncating; sync before rename | 2.A, A1 |
| Reviewer 3, architect A | One storage reserve in the core's file layer. The 4 GiB for delta files goes with it, in D | 2.A, 4, A1 |
| Reviewer 4 | The walk keeps the checks of the refusals, and looks at a file again before it overwrites it | 2.C, C1, C2 |
| Reviewer 5 | The text merge limit is on lines and matches, measured in QuickJS | 2.C, C3 |
| Reviewer 6 | A large push keeps the large job; `readFile` asks for all it needs, in one step | 2.A, 2.B |
| Reviewer 7 to 13 | `r+` needs both permissions; commit checks again; what stays half-written; equal ids; old temporary files; `Column.row`; a clone cannot resume | in place |
| Architect B | Changed rows of section 4 are copied into the limits audit | 4 |
| Architect | The guide teaches `duplex: "half"` and calls its absence a deviation; the memory error names it | 2.B, B2 |
