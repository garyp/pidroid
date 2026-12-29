# Git packs in the extension: design and plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Any repository clones, fetches and checks out if it fits in storage, and a few changed files in it can be
added, committed and pushed, without any git command restarting the runtime.

**Architecture:** The core gains one small general module, `pidroid:bytes` (inflate and hash in pieces, CRC-32). The
`git` built-in does the rest in JavaScript over the call's `ExecutionEnv`: it receives and indexes packs, reads
objects, checks a clone out, and reads and writes the git index as streams. isomorphic-git keeps the protocol, refs,
config, merges and options.

**Tech stack:** TypeScript in `runtime-js/src/builtins/git/`; Rust (`flate2`, `sha1`, `sha2`, `crc32fast`, `rquickjs`)
in `core/runtime/src/shims/`; isomorphic-git 1.46.0.

**Spec:** ticket pid-5sk5 and this document. Evidence: `architecture/review-2.5.0/` in the project files
(`large-git-clones.md`, `spike/result.md`, `spike/spike.diff`, and `spike/limits/`, the harness and prototype behind
section 1). Replaces `2026-12-28-large-git-clones.md`, whose Rust engine is not merged. The design review is
`architecture/review-2.5.0/git-packs-in-the-extension.md` in the project files; its corrections are in this text.

**Branch:** `claude/project-thread-ho193m`, with the Rust engine reverted. The shared fixes (Buffer encoding, listeners,
isomorphic-git 1.46.0) are on `main` (#354).

## 1. What decides the design (measured 2026-12-28)

Desktop, 4 cores, optimised build, runtime in its own process, default 256 MiB heap and 2 s CPU slice. `main` is
0c2820cd. "Spike" is `spike.diff`. The repositories have N files of about 60 bytes, 20 to a folder, prepared on disk so
that a command can be tried where a clone fails. Works / fails are the largest count that worked and the smallest that
failed among 2,000, 5,000, 10,000, 20,000, 40,000, 60,000 and 100,000. Every failure restarted the runtime.

| Command | main | Spike | Prototype for this plan |
|---|---|---|---|
| clone | 5,000 / 10,000 | Linux, 98,370, works; 500,000 fails (heap; tried with 2efe2dbf added) | Task 5 |
| `add` of 3 named files | 20,000 / 40,000 | 10,000 / 40,000 (20,000 not run) | 500,000 works, 1.5 s |
| `add .`, 3 files changed | 5,000 (18 s) / 10,000 (restarted once, 88 s once) | 10,000 (114 s, every file re-read) / 20,000 | 500,000 works, 26 s |
| `status` of one file | 60,000 / 100,000 | 60,000 / 100,000 | Task 6 |
| `commit` | 60,000 (8.6 s) / 100,000 | 60,000 (7.6 s) / 100,000 | 500,000 works, 11 s; 100,000 in 0.6 s |
| `push` of that commit | 100,000 works (12.8 s) | 40,000 / **60,000** | 500,000 works, 0.4 s |
| `statusMatrix` | 10,000 / 20,000 (heap) | 5,000 / 10,000 (every file re-read) | 40,000 / 100,000 (heap) |

What each row means:

- **The spike's "add fails at 10,000" was probably add-all,** which is at its limit there. Adding named files reaches
  further, but fails too.
- **Main has the same index limits.** The spike did not cause them. But main cannot clone 10,000 files, so few
  repositories on a phone reach them today.
- **The spike made push worse than main** at 60,000 files. Its object reads come from a cache and never pause.

**A phone is slower.** With the slice cut to 0.5 s, to imitate a phone four times slower, main fails to clone 5,000 files,
to add one named file among 10,000, to commit among 20,000, and to push one new 2 MB file. No phone was measured.

**File size is a limit on main too, whatever the count** (2,000-file repository): pushing one new 10 MB file restarts
the runtime (4 MB works), adding a 15 MB file exhausts the heap, and a clone with a 47 MB pack is refused.

**The prototype** (the spike, 2efe2dbf, pauses in isomorphic-git's index reader and about 150 new lines; thrown away) streams the index and writes only trees that are missing. Real git's
`fsck` and `status` are clean after add, commit and push at every size tried (2,000 to 500,000 files). Peak memory of those commands at 500,000
files was 46 MiB, and 87 MiB for `add .`.

### So

**Condition (b) needs a streaming index update, commit and push in 2.5.0.** Neither main, the spike nor the Rust engine
meets it: named `add` fails at 40,000 files on a desktop and near 10,000 on a slow phone, and Linux has 98,370. The part
needed is Tasks 6 and 7, about 2 hours, not all of pid-pqqz.

| Condition | Met? | How |
|---|---|---|
| Progress throughout, Stop ends it | yes | every phase reports; every loop runs through `Pace` |
| (a) no git command restarts the runtime | yes, as far as tests can show | own code for the large jobs; one guard on the index for the rest; limits refused before work starts |
| (b) a few files in a huge repository | yes, up to the clone limits in section 4 | Tasks 6, 7 |
| (c) nothing worse than main | yes for every repository main can clone | see the exception below |
| (d) refusals | `add` needs none; whole-tree commands above 10,000 files | section 3, "Whole-tree commands" |

The exception to (c): main on a desktop ran `checkout` at 40,000 files, for a repository copied into place that main
could not have cloned. This plan refuses it above 10,000, because that command failed at 20,000 with the 0.5 s slice.

## 2. Core surface

### New surface

1. `pidroid:bytes`, a public module.
2. `CompressionStream`'s total output is no longer capped at 64 MiB; `DecompressionStream`'s still is.
3. The file layer's message for a full disk: `<path>: your phone's storage is full`. Its code stays `unknown`, since
   `FileErrorCode` is Pi Durable's closed list. So the ending is how an extension recognises a full disk: it is public
   API, stated in `extensions.md` ("the message ends with …") and pinned by a test.

No host function, permission, manifest key or stored format. `INTERFACE_VERSION` stays unless `interface_pin` says
otherwise. If the architect's design adds surface later, it comes back for review.

**Commitments that apply** (`docs/architecture.md`): OD-35 (extension on official APIs, lean core), OD-13 (hostile packs
stay in the runtime's own process), OD-34 (the git code stays changeable on the phone), OD-8.

**Nearest existing mechanisms, and why they do not serve:**

- `DecompressionStream` does not say how much input a stream took, and refuses bytes after its end. In a pack that is
  the only way to find the next object. It is also asynchronous for each of 400,000 objects, and capped at 64 MiB.
- `crypto.subtle.digest` needs all the bytes at once. There is no CRC-32 at all, and a pack index requires one.
- `fetch`, `openBinaryReader`, `appendFile` and `renameFile` already do the rest, so nothing is added for them.

### `pidroid:bytes`

```ts
/** Inflates one stream at a time and says how much input it took. */
export class Inflater {
  /** `"deflate"` is zlib, `"deflate-raw"` has no header: `DecompressionStream`'s names. */
  constructor(format?: "deflate" | "deflate-raw"); // default "deflate"
  /** Input bytes the last `push` took. */
  readonly used: number;
  /** Whether the stream has ended, its checksum included. */
  readonly done: boolean;
  /** Inflates `input[start, end)` until `max` bytes are made, the input runs out or the stream ends. */
  push(input: Uint8Array, start?: number, end?: number, max?: number): Uint8Array;
  /** Ready for a new stream, whatever happened before. */
  reset(): void;
  /** Gives its memory back at once. */
  close(): void;
}

/** A digest made in pieces. A string counts as its UTF-8. */
export class Hasher {
  constructor(algorithm: "SHA-1" | "SHA-256");
  update(data: Uint8Array | string): this;
  /** The digest. The hasher is spent. */
  finish(): Uint8Array;
}

/** The CRC-32 (IEEE) of `data[start, end)`, going on from `seed`, the CRC of what came before. */
export function crc32(data: Uint8Array, start?: number, end?: number, seed?: number): number;
```

| Rule | Value |
|---|---|
| Defaults | `start` 0, `end` `data.length`, `seed` 0, `max` 1 MiB |
| Most output of one `push` | 4 MiB; a larger `max` counts as 4 MiB. No limit for a whole stream |
| Input of a call | no limit of its own; it is in the heap already |
| Open inflaters | 64 for each extension, and 256 in the whole runtime, which Rust counts itself, whatever extension JavaScript names; the next constructor throws `RangeError("too many open inflaters")` |
| Bad stream | `TypeError("inflate: <reason>")`; until `reset`, `push` throws again |
| `push` after `done` | returns no bytes, `used` 0 |
| `max` of 0, a range outside `input`, a fraction | `RangeError("bad range")` |
| A detached buffer, not a `Uint8Array` | `TypeError` |
| `push` or `reset` after `close`, `update` or `finish` after `finish` | `TypeError("closed")`; a second `close` does nothing |
| Unknown format or algorithm | `TypeError("unsupported …")` |

- **Progress is certain:** when `push` returns no bytes, takes none and is not `done`, it needs more input. With no
  more input to give, the stream is cut off. The caller checks that; `push` does not throw for it.
- **Results are copies.** They are the caller's, and count against the runtime's heap. The input is only read.
- **Native state lives as long as its JavaScript object.** `Inflater` (about 44 KB outside the heap) and `Hasher` hold a
  `#[rquickjs::class]` value, so dropping the object, closing it or ending the runtime frees it. There are no ids and no
  registry, unlike the spike.
- **Calls are synchronous** and use the caller's CPU slice. An extension must still pause between them.
- **Any extension may use it, with no permission.** It computes on bytes the extension already has and reaches nothing.
  Extension tests get the real module.
- Exports are `ext`, `Inflater`, `Hasher` and `crc32`. The spike's one-call `digest` is left out: a `Hasher` does it.

## 3. The extension

```
runtime-js/src/builtins/git/
  index.ts       the tool: options, refusals, which path a command takes
  pace.ts        Pace, Turns
  files.ts       must, Pages (cached range reads), Output (buffered writes; whole in /shared)
  entries.ts     a pack entry's header, and inflating its data
  sort.ts        sorting object ids in pieces
  delta.ts       delta application in memory and through files
  receive.ts     receivePack: scan, resolve deltas, write the .idx
  objects.ts     ObjectStore: find, read, stream, expand, over packs and loose objects
  iso.ts         what isomorphic-git is given: hooks, guarded fs, upload-pack http
  checkout.ts    a clone's checkout and first index
  git-index.ts   the index as a stream; add, remove, one-file status
  trees.ts       trees from the index; objects a push needs
  pack-write.ts  a push's pack
```

`fs.ts` goes: `undoableFetch` is not needed (below) and `addKeepingSymlinks` moves into `git-index.ts`.

**Pausing.** `Pace.due()` is true 20 ms after the last pause. **No loop over objects, files or bytes runs more than
4,096 items or 256 KiB between checks.** This includes sorting, filling tables, deltas and cached object reads. It is
stricter than the slice needs, because another conversation's reply takes about ten turns of the event loop: the spike's
sort ran only about 0.4 s at a time (estimate), and that made a reply wait 3.9 to 5.2 s.

**The sort.** Radix by one byte at a time, as in the spike, with a check every 4,096 items in each of its four loops
(count, starts, place, copy back). A group whose names are all equal is recognised in one pass and left as it is,
instead of going through all 20 bytes.

**Receiving.** isomorphic-git runs `clone` (from Task 5 with `noCheckout`), `fetch` and `pull` as today. The `http` client it is
given takes over the answer to `git-upload-pack`:

1. It reads the `shallow`, `unshallow`, `ACK` and `NAK` lines, then streams the side-band pack to `receivePack`.
2. When the `.pack` and `.idx` are in place, it returns those lines and an empty pack. isomorphic-git skips an empty
   pack (`emptyPackfile`) and only then moves refs and the shallow boundary.

So a stop or crash leaves refs that name what is there, with nothing to undo. Refs, tags, pruning, depth and tracking
stay isomorphic-git's. The earlier Rust design found that this works; Task 4 pins it.

**Packs.** `ofs-delta` and `ref-delta` both work, the base in the pack before or after its delta. isomorphic-git does not
ask for thin packs (its `_fetch` says so), so a server may not send one. If one does, the base is read from the
repository and appended to the pack, as `git index-pack --fix-thin` does. Until the index is written, files are named
`tmp_pack_<random>` and so on. A receive first deletes `tmp_*` files in `objects/pack` older than an hour.

**Memory.** A receive has one budget, `RECEIVE_BUDGET` = 128 MiB, half the default heap. The other half is for the
bundle, the conversations and every other extension. What the budget pays for, at the largest pack taken:

| Part | At 1,500,000 objects |
|---|---|
| Tables: 37 bytes an object while receiving, 49 while resolving deltas, 45 while sorting; up to 73 where deltas name their bases by id, and then fewer bases are held | 70 MiB |
| Page cache of the pack | 8 MiB |
| One delta and one result, each up to `IN_MEMORY` = 8 MiB | 16 MiB |
| Bases held for later deltas: what is left, at most 48 MiB | 34 MiB |

Objects and bases past those sizes go through files. Tables grow by half, one column at a time, so a grown column is
held twice for a moment: at most 19 MiB more while receiving, when no base is held. A pack of more than 1,500,000 objects
is refused from its header. The header is the first thing the server sends after counting, so nothing has been
downloaded or written yet.

**One large job at a time in the runtime.** A receive, or a clone's checkout, waits for the one before it, in any
conversation and any folder (`largeJobs` in `pace.ts`). The wait comes before the request to the server, reports the
phase `Waiting for another git download`, and ends with Stop.

**isomorphic-git's hooks.** `build-config.json` patches it at these places, each text matched exactly once. The hook is
`objects` on the `fs` the tool gives it (`fs._original_unwrapped_fs.objects` inside), which only this extension sets, so
other users of isomorphic-git are unaffected. It is not on `cache`: `branch`, `stash` and others start an empty `cache` of
their own (1.46.0 lines 8859, 10625, 10677, 10762, 18421, 18628), and would then read whole packs. Node tests see the
patches only in a bundle made with `agent: true, nodeExternal: true`.

| Place | Change |
|---|---|
| `_readObject`, first line | with the hook, `return objects.read(oid)`, in the format `content` whatever was asked, as for any packed object |
| `hasObject`, first line | `return objects.has(oid)` |
| `_expandOid`, first line | `return objects.expand(oid)` |
| `_push`, its three `listObjects` calls | `objects.newObjects(commits, finish)`; nothing for the two `skipObjects` sets. Only `push` and `packObjects` get this and `pack` |
| `_pack`, first line | `return objects.pack(oids)` |
| `mergeTree`, first line | `await objects.merging(ourOid, baseOid, theirOid)`, which refuses trees that are too large. Only the commands that merge get it |
| `GitIndex.fromBuffer` and `toObject`, their loops | `await` a timer every 1,024 entries |

Why patches: the alternative is the spike's `fs` that shows packed objects as loose ones. It needs no patch, but copies
each object twice, checksums it in JavaScript in one stretch, and cannot help push. The cost is a check of these places
on each update; the build fails if a text is gone. Offer the pauses and an object-source option upstream. The patches are
a debt: they go from three places to about ten, and only PiDroid's own build can apply them, so moving git out to a
standalone extension (pid-2rqs) needs its own patched copy of isomorphic-git, unless upstream takes the hooks.

**Whole-tree commands** (`statusMatrix`, `checkout`, `merge` and `pull` that need a checkout, `cherryPick`,
`resetIndex`, `listFiles` and any other that loads the index) stay isomorphic-git's. They read the index through one
function of the guarded `fs`, which reads its header first. Above `MAX_INDEX_FILES` = 10,000 it refuses:

> This repository has more than 10,000 files. PiDroid cannot run git status, checkout, switch or pull on one that large
> yet. Clone, add, commit and push still work.

The index may be of another commit, or missing after a clone with `noCheckout`. So the trees that such a command loads
are counted too (`checkTree` in `trees.ts`), a folder each time it is in the tree, and refused with the same text. What
a pull or merge finds only as it runs is counted then: the merge's three trees before they are walked, and the new
commit before the branch moves. An index, or a tree that would make one, over 2.5 MB is refused as well, since
isomorphic-git's work grows with the paths: "The paths of this repository's files are too long for PiDroid to run git
status, checkout, switch or pull. Clone, add, commit and push still work."

A tree with more than `MAX_FOLDER_ENTRIES` = 3,000 files and folders directly in one folder is refused too, as
isomorphic-git works on a whole folder in one go (pid-nz33): "The folder <path> has more than 3,000 files. PiDroid cannot run git
status, checkout, switch or pull on it yet. Clone, add, commit and push still work." (the top folder is "The top folder
of this repository"). `HEAD` stands for the index and the work tree in this check, so files that are staged but not committed can get past it.

`pull` checks the present index and commit before it fetches. A refused command changes nothing in the work tree, the
index or the branches; a refused `pull` keeps what it fetched. While file writes that hold more than 8 MiB are
waiting, `objects.read` and file reads wait too, so a checkout of many files does not hold them all.

**Commands the extension does itself**, at any file count:

- `add` with `filepath` a file, a folder, `.` or a list. It compares size and time with the index and reads only files
  that differ, new files (unless ignored; `force` as today), and files changed no earlier than the index was written.
  Files are hashed and stored in pieces, so any size works. Symbolic links keep mode 120000, executables 100755. With
  `core.autocrlf` set, isomorphic-git's `add` runs instead (`parallel: false`), under the 10,000-file guard.
- `remove` of files and folders.
- `status` of one file: isomorphic-git's, with `refresh: false`, over an index holding only that path. Writing that
  index throws.
- `commit`: the tree comes from the index stream. A tree equal to HEAD's at the same path is not looked up; another is
  written only if missing. isomorphic-git's `commit` then runs with that `tree` and an empty index, so `amend`,
  `author`, `parent`, `ref` and the rest behave as today. An unmerged entry is refused before, with its
  `UnmergedPathsError`.
- `push`: objects to send come from comparing trees with the commits the remote has, so unchanged folders are not read.

An index update writes `.git/index.lock` and renames it over `index`. A lock left by an app that was killed is replaced:
`repoTurns` keeps PiDroid's own commands apart, and refusing, as real git does, would block the repository for good.
In `/shared`, which has no rename and no append, the new index is made in memory and written over `index` in one call. An
index over 32 MiB there is refused: "This repository's index is over 32 MB, too large for a folder in /shared. Clone it
into /files." Unchanged entries are copied byte for byte.
Optional extensions of the index (such as `TREE`) are dropped. Version 4, and required extensions, are refused:
"This repository's index is in a format PiDroid cannot read." Commands on one repository's index take turns
(`repoTurns`, by folder).

**Clone's checkout.** Files are written in pack order, then the index as a stream with the sizes and times that
`listDir` reports. Names are kept in one byte array, not one object each: about 70 bytes a file (estimate) in place of
the spike's roughly 500.

- A symbolic link becomes a file holding its target, a submodule an empty folder. Both keep their mode in the index.
- `.`, `..`, `.git` in any case, and names with `/`, a backslash after `..`, or a zero byte fail the clone.
- A name that is not UTF-8, is over 255 bytes, or matches another but for case in `/shared` is skipped. The result lists
  them: `{"skipped": ["…"]}`, at most 100 names and a count. Otherwise the result is `null`, as today.
- A file `.git/pidroid-clone` exists until the clone is complete. Any other command there answers: "The clone in <dir>
  did not finish. Clone it again." A clone into such a folder empties it and starts over. There is no resuming.
- On any failure or Stop, what the clone made is removed, as today.

**`/shared`** has no rename and no append, and its open readers hold at most 64 MiB together, each its whole file. There
an `Output` keeps its bytes and writes the file in one call, up to 32 MiB. The pack is written under its final name and
the `.idx` last; a pack without an index is ignored. A pack over 32 MiB is refused while it arrives: "A repository in
/shared can be up to 32 MB. Clone it into /files." `add`, `remove`, `commit`, `fetch` and `push` there work as on main.

**Storage.** On any failed write, whatever its message, the job removes its files. When the message ends with `your
phone's storage is full`, it answers "Your phone's storage is
full. 1.2 GB had arrived." or, in a checkout, "… The files need 4.0 GB." Free space is not asked beforehand: that would
need a new host function, and the answer can change during the clone.

**Progress.** Phases, in order: `Connecting`, the server's own (`Counting objects`, `Compressing objects`), `Receiving
objects`, `Resolving deltas`, `Writing the index`, `Finding files`, `Updating workdir`, `Finishing`. All but the first
have counts where they are known. At most one report every 200 ms, and at least one a second while work goes on.

**Silence.** A server that sends nothing for 60 s ends the command: "The server stopped sending. Try again." That covers
one that takes the request and never answers, and one that stops within its answer. (pid-tuoh)

**Other commands that could exhaust memory.** `log` without `depth` returns at most 1,000 commits, and `depth` at most
10,000. A result cut there says so, in the text the assistant reads: "Only the newest 1,000 commits are shown. Pass
`depth` for more." Otherwise it would report a wrong count. `readBlob` of a file up to 16 MiB converts only the 256 KiB it can show. `indexPack` runs `receivePack` over the
file and answers `{ packfile, objects }`, not every id.

**Not changed:** Add from git for skills (`skill-source.ts` is core and keeps its 32 MiB download and 16 MiB object
limits, which it names), `/files/repos/pidroid`'s use offline, approvals, credentials and force-push cards.

## 4. Limits that remain

| Limit | Message or reason | What removes it |
|---|---|---|
| Whole-tree commands: 10,000 files | above | own status first, then checkout, pid-pqqz in 2.6.0 |
| One fetched pack: 1,500,000 objects | "This repository's history has more than 1.5 million objects, which is more than PiDroid can clone yet. Clone it with less history, for example depth 1." | tables in files, pid-859d |
| Clone: 1,000,000 files | "This repository has more than 1,000,000 files, the most PiDroid can check out." | the same |
| `checkout`, `merge`, `pull` of a file over 32 MiB | "<path> is over 32 MB. PiDroid can clone a file that large but not check it out later." | own checkout |
| Push of more than 32 MB | "This push sends more than 32 MB. Push fewer commits at a time." `fetch` takes a whole body of 32 MiB | streamed request bodies |
| Clone: a path of 4,096 bytes | "This repository has a file with a path longer than 4,096 bytes, more than storage takes. Clone it with noCheckout." | nothing: storage takes no longer one |
| An object made from deltas: 2 GB. Git makes no deltas for a file over 512 MB, and a file stored whole has no limit | "This repository has a file over 2 GB that it stores as changes to another file. PiDroid unpacks such a file only up to 2 GB." | nothing: a pack of 1 KB can ask for any size |
| Temporary files of objects made from deltas: 4 GB at once | "Unpacking this repository takes more than 4 GB of temporary files, the most PiDroid uses." | the same |
| A server's lines before the pack: 8 MB | "The server sent more than 8 MB before the files. Try again, or clone with another depth." | the same |
| `/shared`: 32 MB for a pack, and for the index | above | a rename and range reads there |

The first two go in `known-limits.md` (Task 8): a user who clones a large repository would not expect them. Those on
paths, deltas and the server's lines do not: only a repository made to do harm meets them.

LFS files stay pointer files, submodules are not fetched, and SHA-256 repositories are not supported, as today.

## 5. Tasks

| Task | Needs | Estimate |
|---|---|---|
| 1. Shared fixes, storage message, compression cap | none | 30 min |
| 2. `pidroid:bytes` | none | 60 min |
| 3. Receive and index a pack | 2 | 80 min |
| 4. Object store, isomorphic-git hooks, fetch | 1, 3 | 80 min |
| 5. Clone: checkout, cleanup, progress | 4 | 60 min |
| 6. Index: add, remove, status, commit | 3 (`files.ts`, `pace.ts`), 4 | 75 min |
| 7. Push | 4 | 40 min |
| 8. Device runs, docs, tickets | all | 75 min |

About 8.5 hours of agent work, and 2 more for reviews. With 1 beside 2, and 5, 6 and 7 at once after 4, about 6 to 7
hours elapsed. These are estimates; the spike's 1,400 lines took 1.5 hours. Tasks 1 and 2 can merge alone.

This design is the architect's, so a fresh reviewer checks it against `docs/architecture.md` before Task 2, and the PR
lists section 2's "New surface".

## Global Constraints

- The extension imports only the public import map, isomorphic-git and its own folder. The core does not name git.
- No declared size or count is trusted for an allocation. No recursion over deltas or trees.
- `RECEIVE_BUDGET` 128 MiB, `IN_MEMORY` 8 MiB, `HELD` at most 48 MiB and what the budget leaves, page cache 8 MiB while
  receiving and 16 MiB for an open repository, `RUN_MS` 20, `CHECK_ITEMS` 4,096, `MAX_PACK_OBJECTS` 1,500,000,
  `MAX_FILES` 1,000,000, `MAX_INDEX_FILES` 10,000, `MAX_INDEX_BYTES` 2,500,000, `MAX_READ` 32 MiB, `IDLE_MS` 60,000.
- A refusal comes before any change to the repository.
- Comments describe the code as it is, without ticket numbers. User text is plain and names the limit.
- Rust and shim tests: `cargo nextest`. JavaScript: `npm test`. After `npm run build`, run `pidroid-prefill` before Rust
  tests that count base builds.

## Review Focus

1. **A file edited in the same moment as the last `add`** (same size and time as the index): it must still be added. Test
   in Task 6.
2. **Storage fills during a clone while another conversation is working:** the clone's folder goes, and the other
   conversation carries on and is saved. Test in Task 5.
3. **Two git calls on one repository in one turn** (`add a`, `add b`): both are staged. Test in Task 6.
4. **A repository that 2.4.0 cloned or committed to:** its packs, loose objects and index open unchanged, and 2.4.0's
   index is not rewritten by a read. Test in Task 4.
5. **The app is killed during a clone, then the assistant uses the folder:** it is told the clone did not finish. Test in
   Task 5.

---

### Task 1: Shared fixes, storage message, compression cap

**Files:** `core/pidroid-core/src/vfs/mod.rs`; `core/runtime/src/shims/natives.rs`; `agent-docs/docs/extensions.md`; tests
in `core/pidroid-core/tests/shims.rs` and `vfs/mod.rs`.

**Interfaces:** Produces: the file layer's message ends with `your phone's storage is full`; `CompressionStream` of any
total length.

- [x] Both shared fixes are on `main` (#354). Run `npm test -- --test-name-pattern Buffer` and `cargo nextest run -p pidroid-core
  --features test-hooks shims`. Expected: PASS.
- [x] Failing test `a_full_disk_says_storage_is_full`: `FsError::io("/files/a", &io::Error::from(ErrorKind::StorageFull))`
  has code `unknown` and message `/files/a: your phone's storage is full`. `extensions.md` states the ending, and the
  test checks that it does.
- [x] Failing test `a_compression_stream_has_no_total_limit`: 80 MiB of random bytes in 1 MiB chunks through
  `CompressionStream("deflate")` gives more than 64 MiB. The existing test that a decompression bomb stops at 64 MiB
  still passes.
- [x] Implement: a `StorageFull` arm in `FsError::io`; `ZLIB_STREAM_OUTPUT_MAX` only for decoders. Run both. PASS.
- [x] Commit `Say when storage is full, and let a compression stream be any length (pid-5sk5)`.

### Task 2: `pidroid:bytes`

**Files:**
- Create: `core/runtime/src/shims/bytes.rs`, `runtime-js/src/pidroid/bytes.ts`, `runtime-js/test/native-bytes.mjs` (the
  native classes for Node tests, over pako and `node:crypto`), `core/pidroid-core/tests/bytes.rs`
- Modify: `core/runtime/src/shims/{mod,natives}.rs`, `core/runtime/Cargo.toml` (`crc32fast = "1"`, already in the lock
  file through flate2), `runtime-js/build-config.json`, `src/entry.ts`, `src/ext-test.ts` (the real module),
  `src/pidroid/modules.d.ts`, `test/derived.test.mjs`, `test/pidroid-modules.test.mjs`, `agent-docs/docs/extensions.md`

**Interfaces:** Produces section 2's API exactly. The spike's `bytes.rs` has the inflate loop to start from; keep that,
and replace its ids with `#[rquickjs::class]` values that hold the state. The count of open inflaters is a counter for
each binding's `ext`, lowered in `Drop`.

- [x] Failing tests in `bytes.rs`, run in the real runtime:

```rust
inflater_reports_what_it_used            // two streams back to back: the first push stops at the first's end, done
inflater_takes_any_split                 // 100 KB stream, input 1 byte at a time, max 7: the same bytes
inflater_bounds_one_push                 // 64 MiB of zeros, max 1 << 30: 4 MiB returned, done == false
a_bad_stream_throws_until_reset          // TypeError starting "inflate:", twice; reset; a good stream works
a_cut_off_stream_is_not_done             // no bytes, used 0, done false, no throw
ranges_and_misuse_throw                  // each row of the rules table
the_65th_inflater_of_an_extension_throws // another extension still gets one; close() of one makes room
the_runtime_has_a_total_of_its_own       // 256 across made-up extension names, then RangeError
dropped_inflaters_make_room              // 1,000 made in a loop and never closed
hasher_matches_known_digests             // "abc" in pieces, strings and bytes: SHA-1 a9993e36…d89d, SHA-256 ba7816bf…15ad
crc32_goes_on_from_a_seed                // "123456789" == 0xcbf43926, whole and as "1234" then "56789"
```

- [x] Run `cargo nextest run -p pidroid-core --features test-hooks bytes`. Expected: FAIL, no module.
- [x] Implement. Run again, with `npm test` and `interface_pin`. Expected: PASS.
- [x] Document it in `extensions.md`: a table row, and an example that inflates a zlib member and checks its CRC, with the
  rules table's limits and errors.
- [x] Commit `Add pidroid:bytes: inflate and hash in pieces (pid-5sk5)`.

### Task 3: Receive and index a pack

**Files:** Create `pace.ts`, `files.ts`, `entries.ts`, `sort.ts`, `delta.ts`, `receive.ts` in `runtime-js/src/builtins/git/`;
`runtime-js/test/git-receive.test.mjs`; `runtime-js/test/packs.mjs` (builds packs by hand; start from the spike's
`tools/hostile.mjs`).

**Interfaces:** Produces:

```ts
class Pace { constructor(signal: AbortSignal); due(): boolean; pause(): Promise<void> }            // pause throws when cancelled
class Turns { run<T>(key: string, signal: AbortSignal, job: () => Promise<T>, waiting?: () => void): Promise<T> }
const repoTurns: Turns                                                                              // by git folder
function largeJob<T>(signal: AbortSignal, job: () => Promise<T>, waiting: () => void): Promise<T>   // one in the runtime
function must<T>(r: Result<T, FileError>): T
class Pages { static open(env, path, context, page: number, pages: number): Promise<Pages>; size: number;
  peek(at: number, end: number): Uint8Array | undefined; read(at: number, end: number): Promise<Uint8Array>; close(): Promise<void> }
class Output { constructor(env, path: string, context, tooLarge?: string); path: string; size: number;
  readonly whole: boolean; add(b: Uint8Array): Promise<void> | undefined; finish(path?: string): Promise<void> }      // whole in /shared
class TooLarge extends Error {}                                                                     // a refusal by size
function isStorageFull(e: unknown): boolean; function sizeText(bytes: number): string; function isShared(path: string): boolean
class PackError extends Error {}
type Progress = (phase: string, loaded: number, total?: number) => void
type Base = (oid: string) => Promise<{ type: string; bytes: Uint8Array } | undefined>              // for a thin pack
function receivePack(env, context, gitdir: string, source: AsyncIterator<Uint8Array>, base: Base, pace: Pace,
  report: Progress): Promise<{ path: string; objects: number } | undefined>                         // undefined: an empty pack
```

Push `pace.ts` and `files.ts` first; Task 6 uses them.

- [x] Failing tests, each comparing with `git index-pack` or `git verify-pack` where real git takes the pack:

```js
"the_index_is_the_one_git_writes"             // no deltas; ofs-deltas; ref-deltas (git pack-objects --no-delta-base-offset); byte for byte
"a_ref_delta_may_come_before_its_base"
"a_thin_pack_is_completed"                     // git fsck is clean afterwards
"an_object_over_8_mib_goes_through_files"      // and a delta on it; no tmp_ file left
"a_wide_delta_tree_stays_within_the_budget"    // tree-leaf-last.raw: everything held <= RECEIVE_BUDGET
"a_pack_in_shared"                             // no append, no rename: whole writes, the .idx last; one over 32 MiB refused
"one_large_job_at_a_time"                      // the second waits, says so, and Stop ends its wait
"no_run_is_longer_than_the_pace"               // 1,500,000 repeated objects: no gap over 100 ms between pauses
"faults_are_refused_and_leave_nothing"         // cut off at each of 200 places, wrong checksum, wrong size, delta past its base,
                                               // unknown base, base cycle, type 0 and 5, trailing bytes, object count too high and too low
"too_many_objects_is_refused_from_the_header"  // count 2,100,000: nothing written
"a_failed_write_leaves_nothing"                 // whatever its message
"stop_leaves_nothing"                          // during receiving, deltas and the index
"stale_temporary_files_go"                     // tmp_pack_x 2 hours old goes, one 1 minute old stays
```

- [x] Run `node --test test/git-receive.test.mjs`. Expected: FAIL.
- [x] Implement from the spike's `pack.ts`, with section 3's sort, checks, names and limits. A ref-delta's base is found
  after the scan through the sorted names of the whole objects, again as each delta is named.
- [x] Run. Expected: PASS. Commit `Receive and index git packs in the git extension (pid-5sk5)`.

### Task 4: Object store, isomorphic-git hooks, fetch

**Files:** Create `objects.ts`, `iso.ts`, `runtime-js/test/git-objects.test.mjs`. Modify `index.ts`, `http.ts` (silence),
`build-config.json` (patches), `test/git.test.mjs`, `docs/agent-memory/dependency-patches.md`.

**Interfaces:** Consumes Task 3. Produces:

```ts
class ObjectStore {
  static open(env, context, gitdir: string, pace: Pace, room?: () => Promise<void> | undefined): Promise<ObjectStore>
  has(oid: string): Promise<boolean>
  read(oid: string): Promise<{ format: "content"; type: string; object: Buffer }>  // up to MAX_READ; isomorphic-git's NotFoundError
  stream(oid: string, start: (type: string, size: number) => Sink): Promise<void>  // any size
  locate(oid: Uint8Array): Promise<number>        // a sort key in pack order, -1 when loose or missing
  expand(prefix: string): Promise<string>         // isomorphic-git's AmbiguousError and NotFoundError
  close(): Promise<void>
}
function uploadPackHttp(http, receive: (pack: AsyncIterator<Uint8Array>) => Promise<unknown>, report: Progress, signal): GitHttp
class Writes { during(bytes, write); room() }                    // file writes under way; reads wait past 8 MiB
function checkIndex(env, context, gitdir): Promise<void>          // refuses an index over MAX_INDEX_FILES
function guardedFs(fs, env, context, gitdir, op, writes): NodeFsPromises  // the same, for a command that loads the index
```

`newObjects` and `pack` join the hook in Task 7; until then those two patches are not added.

- [x] Failing tests: `fetch_stores_the_pack_before_it_moves_a_ref` (the fs records the order), `a_stopped_fetch_leaves_the_refs_and_shallow_file_as_they_were`,
  `fetch_with_nothing_new_writes_no_pack`, `a_pull_fast_forwards`, `depth_can_be_deepened`, `a_repository_from_2_4_0_opens`
  (fixture cloned with main's bundle; log, readBlob, status; `.git` unchanged), `a_short_oid_expands`,
  `objects_from_a_second_pack_are_found_after_a_fetch`, `a_silent_server_ends_the_fetch` (`IDLE_MS` set to 50; one that
  never answers, and one that stops midway), `a_fetch_in_shared`,
  `whole_tree_commands_refuse_a_large_index` (an index of 10,001 entries: each command named in section 3 gives the
  message; no file changes), `each_patched_text_occurs_once`.
- [x] Failing Rust test `the_largest_pack_leaves_the_heap_room`, in the real runtime child with the default heap: a pack of
  1,500,000 objects that also has a wide tree of large deltas, with a second clone started meanwhile. Both end, the
  second after the first, and the runtime does not restart.
- [x] Implement. The existing `undoableFetch` tests keep their assertions and pass without it; then remove it.
- [x] Run `npm test` and `cargo nextest run -p pidroid-core --features test-hooks git_tool skills_git source_edit`. PASS.
- [x] Commit `Fetch through the git extension's own pack reader (pid-5sk5)`.

Task 5 adds to the design: a name that cannot be stored stays in the index, marked `skip-worktree` (index version 3), so
that a commit keeps the file; the result has a `count` only when more than 100 names were skipped.

### Task 5: Clone

**Files:** Create `checkout.ts`, `runtime-js/test/git-checkout.test.mjs`. Modify `index.ts`,
`core/pidroid-core/tests/git_tool.rs`.

**Interfaces:** Consumes `ObjectStore`, `receivePack`. Produces
`checkoutNew(env, context, store: ObjectStore, dir: string, commit: string, pace: Pace, report: Progress): Promise<{ skipped: string[] }>`.

- [x] Failing Node tests: `real_git_sees_a_clean_status` (modes 100644, 100755, 120000, 160000, empty repository, unborn
  branch, a tag as `ref`, `noCheckout`), `unsafe_names_fail_the_clone`, `names_that_cannot_be_stored_are_listed`,
  `names_that_differ_by_case_in_shared`, `an_unfinished_clone_is_named_and_replaced`,
  `progress_never_pauses_for_a_second` (all phases, in section 3's order).
- [x] Failing Rust tests in `git_tool.rs`, in the real runtime child, with the default heap:

```rust
clones_100_000_files                    // and 500,000 files, #[ignore] for the release: peak of the child under 200 MiB
clones_a_file_of_300_mb                 // peak under 150 MiB
clones_with_a_quarter_of_the_cpu_slice  // cfg.limits.cpu_slice = 500 ms: 20,000 files and the 68 KB hostile pack
a_full_disk_leaves_nothing              // data on a 64 MB tmpfs (skipped without one); the other conversation answers and is saved
stop_ends_a_clone_in_each_phase         // within 2 s, and no folder left
```

- [x] Implement. Keep names in one byte array with offsets. Sort places with two typed arrays, not one float that packs both.
- [x] Run both. Expected: PASS. Commit `Check a clone out in pieces (pid-5sk5)`.

### Task 6: Index: add, remove, status, commit

**Files:** Create `git-index.ts`, `trees.ts`, `runtime-js/test/git-index.test.mjs`. Modify `index.ts`,
`core/pidroid-core/tests/git_tool.rs`. Delete `fs.ts`.

**Interfaces:** Consumes `Pages`, `Output`, `Pace`, `repoTurns`, `ObjectStore`. Produces:

```ts
interface Entry { path: Uint8Array; mode: number; oid: Uint8Array; size: number; mtimeMs: number; stage: number; intentToAdd: boolean }
function eachEntry(env, context, gitdir, pace, visit: (e: EntryView) => Promise<void> | void): Promise<number>  // checks the checksum; no file: 0
function updateIndex(env, context, gitdir, pace, change: { set: Entry[]; remove: string[] }): Promise<void>
function addPaths(env, context, store, dir, paths: string[], options: { force: boolean }, pace, report): Promise<void>
function onlyPath(env, context, gitdir, path: string, pace): Promise<Uint8Array>                               // an index of at most one path
function treeOfIndex(env, context, gitdir, store, head: string | undefined, pace): Promise<string>
```

`EntryView` gives the same fields over the read buffer without copying. The prototype in `spike/limits/ixproto.ts` has
the stream, the merge and the tree builder.

- [x] Failing Node tests. Each ends with real git: `git status --porcelain`, `git write-tree` and `git fsck`.

```js
"add_matches_git"               // new, changed, same size changed, folder, ".", list, ignored, force, ignored but tracked,
                                // executable, symlink entry, file to folder, folder to file, "a.c" beside "a/b", non-ASCII names
"a_file_changed_in_the_same_moment_is_added"
"an_unchanged_file_is_not_read" // 1,000 files, 1 changed: one file read
"adding_a_missing_path_fails_and_stages_nothing"
"two_adds_at_once_both_count"
"add_ends_a_conflict"           // stages 1 to 3 replaced by stage 0; commit before that is refused
"autocrlf_goes_to_isomorphic_git"
"a_40_mb_file_is_added"         // and one of 100 MB
"index_version_3_and_4"         // 3 with intent-to-add works and is left out of the commit; 4 is refused, unchanged
"commit_options_behave_as_before" // amend, author, committer, parent, ref, noUpdateBranch, disallowEmpty, first commit, detached HEAD
"status_of_one_file_matches_isomorphic_git" // each of its answers; the index file is not rewritten
"remove_a_file_and_a_folder"
"stop_leaves_the_old_index"
"a_leftover_lock_is_replaced"
"in_shared"                     // add, remove and commit with no rename and no append; an index over 32 MiB is refused
```

- [x] Failing Rust test `a_few_files_in_a_huge_repository`: 100,000 files, `cpu_slice` 500 ms. `status`, `add` of three
  files, `add .`, `remove` and `commit` all succeed, no restart, and each but `add .` ends within 10 s.
- [x] Implement. Run both. Expected: PASS. Commit `Add and commit in a repository of any size (pid-5sk5)`.

### Task 7: Push

**Files:** Create `pack-write.ts`, `runtime-js/test/git-push.test.mjs`. Modify `trees.ts`, `objects.ts`, `index.ts`,
`build-config.json`.

**Interfaces:** Produces `newObjects(store, commits: string[], known: string[], pace): Promise<Set<string>>` and
`pack(store, oids: string[], pace): Promise<Uint8Array[]>` (refuses past 32 MiB less 64 KiB), both on the hook.

- [x] Failing Node tests against `git http-backend`: `only_new_objects_are_sent` (one file in 5,000: 1 commit, 3 trees, 1
  blob), `a_file_moved_between_folders`, `a_new_branch_from_an_old_commit`, `a_first_push_to_an_empty_remote`, `an_annotated_tag`,
  `a_push_from_a_shallow_clone`, `a_push_from_shared`, `known_commits_missing_here_are_ignored`, `a_push_over_32_mb_is_refused_before_it_is_sent`.
  The force-push and not-fast-forward tests in `git.test.mjs` stay unchanged and pass.
- [x] Failing Rust test `pushes_with_a_quarter_of_the_cpu_slice`: a 20 MB random file, and a small commit among 100,000
  files.
- [x] Implement: entries deflated with `CompressionStream`, the checksum with `Hasher`. Run both. Expected: PASS.
- [x] Commit `Send only what a push needs, in pieces (pid-5sk5)`.

A pack over 8 MiB is made in the turn of a large job, which the push keeps until it ends. `checkout`, `pull` and
`fastForward` look for a file over 32 MiB before they change anything. `a_few_files_in_a_huge_repository` has the push of
a small commit among 100,000 files.

A shallow clone that shares no commit with the remote's branches (they moved on, and it did not fetch) sends all its
files, or is refused at 32 MB: `fetch` first.

### Task 8: Device runs, docs, tickets

- [x] On a run.cloud emulator, against GitHub: clone `torvalds/linux` at depth 1; edit two files; add them, commit;
  push to a scratch repository through the mock GitHub tunnel. Then: one 300 MB file; the 68 KB hostile pack; Stop in
  each phase; another conversation answering meanwhile. Record times, peak memory and the longest gap between pauses.
- [x] `MAX_INDEX_FILES`: run `statusMatrix`, `checkout`, `merge`, `pull` and `resetIndex` at 10,000 files, with a 0.5 s
  slice on desktop and on the emulator. If one restarts the runtime, lower the limit to what works and tell the product
  manager, since that touches condition (c). Raise it only to a count that all of them pass.
- [x] Rewrite the tool's `description` where it changed (log depth, 10,000 files, sizes). Update `own-code.md` if its
  fetch advice changes.
- [x] `docs/release/known-limits.md`: a repository of more than 10,000 files can be cloned, committed to and pushed, but not
  switched or pulled; a history of more than 1.5 million objects needs a clone with less depth.
- [x] Run `scripts/pr-checks.sh`. PR with "New surface" from section 2.
- [x] Tickets: close pid-5sk5, pid-6o70, pid-1nox, pid-tuoh and pid-7n1o with the results. Rewrite pid-pqqz as the rest for
  2.6.0: own `statusMatrix` first, then checkout, above 10,000 files. File: streamed request bodies for large pushes; offering the
  hooks upstream; a physical arm64 phone run, if the owner has a reason to do one.

Results are in ticket pid-5sk5. Peak memory and the longest gap between pauses were not measured on the emulator; the
desktop tests cover both. pid-5sk5 stays open until product acceptance. A file that holds a delta's base gets a page
cache of up to 24 MiB, within `RECEIVE_BUDGET`: with 1 MiB, Linux's large headers took about a million reads.

## 6. Decisions for the product manager

All four are taken as recommended (product manager, 2026-12-28), with the wording in sections 3 and 4.

1. **Tasks 6 and 7 go into 2.5.0.** Recommended: condition (b) fails without them.
2. **Whole-tree commands stop at 10,000 files.** So in Linux, a user can commit and push but not switch branches or pull a
   change into the files until 2.6.0.
3. **2.5.0 waits 6 to 7 hours of agent time for this.** The part that can ship early without it is Task 1.
4. **History over 1,500,000 objects is refused** with advice to use a smaller depth. Full Linux history is over it.
