# Clone any git repository that fits in storage: design and plan

**Superseded** by [Git packs in the extension](2026-12-28-git-packs-in-the-extension.md). The Rust engine here is only a
fallback and is not merged.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or
> superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax.

**Goal:** Any repository clones, fetches and checks out if it fits in free storage. No fixed cap on an object, a pack or
a repository. No repository restarts or stalls the runtime. Stop and progress work.

**Architecture:** isomorphic-git keeps the protocol, refs, config, commits, merges and push. A small Rust module takes
over what holds whole files in JavaScript today: receiving and indexing a pack, reading objects, hashing files and
checking out. It works on disk through fixed-size buffers. The network request is still the runtime's `fetch`, so
approvals, credentials and redirects do not change.

**Tech stack:** Rust (`flate2`, `gix-hash`, `gix-index`, `rustix`, all in the tree already), isomorphic-git 1.46.0, Pi
Durable.

**Tickets:** pid-5sk5; it covers pid-6o70, pid-1nox and pid-tuoh. pid-7n1o (isomorphic-git 1.46.0) is Task 2.

This replaces the plan of the same name that kept a 32 MiB download cap. Its findings that still
matter are in section 1.

## 1. Findings

### Today (measured earlier on 2026-12-28, main 7f308e02, desktop release build, 256 MiB heap, 2 s CPU slice)

| Repository, depth 1 | Today |
|---|---|
| 5 MiB pack | works, heap peak 112 MiB |
| 20 to 31 MiB packs | runtime heap exhausted |
| 40 to 80 MiB | `LimitExceeded`: one call to the file layer moves at most 32 MiB |
| 100 MiB and more | runtime heap exhausted |
| 10,000 files of 1 KiB; 4 text files of 16 MiB; a delta of 1,000,000 one-byte copies | CPU budget exceeded |
| headers arrive, then silence | runs for ever |

Causes that stay relevant:

1. **`Buffer.toJSON` (a PiDroid bug).** `encode` in `runtime-js/src/boundary.ts` gives `JSON.stringify` a replacer, but
   `toJSON` runs first and turns a `Buffer` into an array of numbers: 16 bytes of heap for each byte. Every git write
   pays it. Fixing only this made 20 and 31 MiB packs work.
2. isomorphic-git holds the whole pack in memory when it fetches (its `_fetch` has a TODO for it) and again for every
   later read of one object (`readObjectPacked`). So a repository with a large pack is unusable after the clone too.
3. Inflating, checksums, index building and delta application have no pause that a callback can reach.
4. Checkout starts every file at once, and the git index is parsed and written in one step.
5. `EventTarget.addEventListener` (`core/runtime/src/shims/globals.js`) scans all listeners, so thousands of file calls
   under one signal are quadratic.
6. Egress limits the wait for response headers (60 s), not for the body.

### Upstream, read 2026-12-28

| Library | Version | What it does with a large object |
|---|---|---|
| isomorphic-git | 1.46.0 (latest) | everything in memory; no option to stream |
| gix-pack | 0.78.0 (gix 0.91.0, latest, in our tree) | `data/input/bytes_to_entries.rs` keeps each entry's compressed bytes in a `Vec`; `cache/delta/traverse/resolve.rs` holds whole bases and results |
| libgit2 | 2.0.0 through git2 0.22.0 (latest) | `indexer.c` streams undeltified objects; `git_packfile_unpack` in `pack.c` holds bases, deltas and results; an object over 2 GiB is refused by default |

No library resolves a delta of a huge object in bounded memory. gix still has no push.

### The spike (a 230-line throwaway in Rust, outside the repository)

It receives a pack on stdin, writes it, indexes it, and reads objects back. Desktop x86_64, 4 cores, release build. Peak
is the process's `VmHWM`. **A phone was not measured**; an earlier spike assumed 2 to 4 times slower.

| Pack | Spike: time, peak | gix-pack | libgit2 |
|---|---|---|---|
| A: one 300 MB random file | 0.7 s, **2 MiB** | 0.9 s, 861 MiB | 2.4 s, 575 MiB |
| B: 6 versions of a 193 MB text file, as deltas (104 MB) | 2.7 s, **2 MiB** | 2.7 s, 570 MiB | 12.3 s, 656 MiB |
| D: 100,000 files (106 MB) | 0.3 s, **6 MiB** | 0.3 s, 116 MiB | 1.0 s, 19 MiB |
| E: one 4 GB file of zeros (3.9 MB) | 3.7 s, **2 MiB** | 5.5 s, 3.8 GiB | refused: too large |
| 1,000,000 small objects | 0.5 s, **40 MiB** | not run | not run |
| a delta of 1,000,000 one-byte copies (5 KB) | 0.2 s, 3 MiB | not run | not run |
| a chain of 300,000 deltas | 0.7 s, 18 MiB | not run | not run |

- For A to E, the million objects, the tiny copies and a 3-delta bomb, the `.idx` is byte for byte the one
  `git index-pack` writes. The 300,000-chain index holds the same entries in another order (its objects repeat).
- Writing objects back out: all of B's blobs (1.1 GB) in 6.6 s at 2 MiB, hashes checked with `git hash-object`; D's
  100,000 files in 4.2 s at 6 MiB; E's 4 GB file in 5.9 s at 2 MiB.
- **The hostile case the design must handle:** a 73 KB pack whose delta tree branches at each of 1,500 levels took
  **1.4 GiB**, because the spike keeps a base while it still has unread children. So all held bases share one memory
  budget, and what is over it goes to disk (section 3).
- A full disk (60 MB tmpfs) ends with `No space left on device` and no panic. 1,500 mutated packs: no panic, though most
  stop at the first damaged object, so this is weak evidence.
- **isomorphic-git needs no patch to receive.** Its `http` client may answer with the shallow and ACK lines plus an
  empty pack; it then writes refs and skips the pack (`emptyPackfile`). In Node, clones of A and D that way passed `git
  fsck`.
- With flate2's current backend here (`miniz_oxide`) instead of zlib-rs: B 3.8 s, D 0.4 s, the rest about the same.
- Stripped library size, engine against an empty library: **+263 KB arm64, +283 KB x86_64**, zlib and SHA-1 included.
  Both are in the core already, so the real cost should be less. libgit2 with no TLS added another 1.26 MB on arm64.

## 2. Options

| Option | Gives | Against |
|---|---|---|
| **A. Hybrid: isomorphic-git, with pack, object and checkout work in our own Rust module** | constant memory; same tool, cards and options; one interface to JS | about 1,500 lines of our own pack code |
| B. gix for the pack work | less code | memory grows with the object (861 MiB for a 300 MB file) |
| C. libgit2 for everything | push and merge included | the same for deltas; C code reading hostile data; cross-compiled C; replaces the tool's interface; GPLv2 with a linking exception |
| D. All of git native with gix | one implementation | no push; every isomorphic-git command would have to be rebuilt |
| E. Patch isomorphic-git to stream | no Rust | a fork of fetch, index, object reads and checkout; bytes still cross the JS boundary and spend its CPU slice |

**Decision: A.** We write this ourselves because no library bounds the memory (`CLAUDE.md`, "Check upstream"). We use
upstream for the parts it does well: `flate2`, `gix-hash` (SHA-1 with collision detection), `gix-index` for the index
file. Licences are MIT or Apache-2.0; no new dependency.

### Decisions recorded (architect)

1. **Remote packs are parsed in the core process.** The skills-from-git ruling (2026-12-27) refused that. It is
   overruled here for four reasons: the owner's goal needs it; the code is a separate crate with `forbid(unsafe_code)`
   and constant memory; the core already reads repositories the agent writes, with gix, and skill archives; and the
   crate sees only files and a byte stream, so it can move to an isolated service later without changing its interface.
   Rejected for now: that service, which costs another Android service and passing files across.
2. **It is a core primitive with an official module, `pidroid:git`.** Every extension gets it, so the `git` built-in
   stays an extension (owner decision 35). Nothing else in the core knows about git: egress hands over a response body
   by id.
3. **The tool keeps isomorphic-git's commands and options.** Nothing changes for the assistant.
4. **`/shared` keeps the JavaScript path** and its limits, since those folders are not on our disk. Its download is
   capped at 32 MiB with a message, so it fails cleanly instead of restarting the runtime.
5. **Add from git has no repository size limit.** It keeps the limits on the skill itself (256 files, 1 MiB each, 4 MiB
   in all), and a 10 minute limit that its message names, because that screen has nobody watching a long job.
6. **32 MiB of storage stays free.** The runtime's databases need room to carry on after a clone fills the disk.

## 3. Design

```
JS  git tool → isomorphic-git ──fetch──▶ egress (unchanged: cards, token, redirects)
                     │                      │ response body, by id
                     └── pidroid:git ──▶ git_store (core module) ──▶ gitpack (crate) ──▶ .git/objects/pack
```

**Receive.** The tool's `http` client makes the `git-upload-pack` request with `fetch`, as today. On a 2xx answer it
passes the body's id to `git_receive` in place of reading it. Rust takes the body from egress, splits the sideband
stream, and writes, hashes and indexes the pack as it arrives. It returns the lines before the pack; the client adds an
empty pack. Because the pack is complete before isomorphic-git moves any ref, a crash can leave an unused pack, never a
ref to something missing. Push requests do not go this way.

**Deltas.** Undeltified objects are hashed as they arrive. Deltas are resolved depth first, inflating the delta in 64
KiB pieces and copying from the base by offset. An object up to 1 MiB is held in memory, all of them together within 32
MiB. Anything over goes into one unlinked spill file, appended to, with freed ranges given back by `fallocate` hole
punching. A linear chain holds two objects at a time. Traversal uses an explicit stack, never recursion.

**Object tables.** 40 bytes an object in memory, up to 1,000,000 objects. Above that they are files: fixed records,
child lists as linked indexes, and the final sort done in 256 parts by first byte. This part was not in the spike.

**Reading.** Rust finds an object through the `.idx` on disk without loading it, across all packs and loose objects. JS
gets contents up to 16 MiB. Over that it gets a clear refusal, and the file can still be stored, compared and checked
out.

**Checkout.** Rust compares the index with the target tree, refuses to overwrite changed files (the same conflict list
as isomorphic-git, unless forced), checks the space needed against what is free, writes files, then replaces the index
last. Links and executables become plain files with their mode kept in the index, as today. It writes the index's stat
fields exactly as `iso-fs.ts` reports them (inode 0, uid and gid 1, ctime equal to mtime); otherwise every later
`status` hashes every file. No filters, hooks or attributes run. A name with `..` or `.git` fails the checkout; a name
the file system cannot hold is skipped and reported.

**Files.** Hashing a file, and storing it as a loose object for `add`, is streamed in Rust too.

**Silence and Stop.** A body that is silent for 60 s fails: "The server stopped sending: nothing arrived for 60 seconds.
Try again." (git servers send keepalives while they count.) Stop sets a flag that every loop checks once a chunk. Long
jobs report phase, done and total about every 500 ms, which the tool passes on as it does now.

**Storage.** Free space is checked every 8 MiB. When it runs out, all temporary files go, a clone's folder goes, and the
message says so: "Storage is full. This checkout needs 4.0 GB and 1.2 GB is free." During the download the size is
unknown, so it says how much had arrived. A file `.git/pidroid-clone` exists while a clone runs; if the app is killed,
the tool calls the folder an unfinished clone, and a new clone into it starts over.

**Hostile packs.** Memory has the bounds above whatever the pack says. Declared sizes are never used to allocate. Work
is on a blocking thread, so it cannot use up the CPU slice. A pack that expands without end meets the storage check, or
Stop. A panic is caught and becomes an error.

**Approvals.** Every host function checks the folder through the broker for the call's lease: `write` on the folder's
contents to receive and check out, `read` to read. The tool declares both today. Egress gives up a body only if it is an
ordinary one (no model budget, no MCP observer).

**Existing repositories** need no migration. Packs, indexes and loose objects are git's own formats, and packs
isomorphic-git wrote are read as they are.

**Later operations.** `status`, `add`, `commit`, `log`, `diff`, `merge` and `cherryPick` stay in JS. They read objects
and hash files through Rust, so file size no longer matters to them. What remains is the number of files, because JS
holds the index: it gets pauses, and a refusal above a measured count (aim: 100,000 files).

## 4. What still has a limit

| Limit | Why | What would remove it |
|---|---|---|
| 32 MiB of storage stays free | the app must keep working | nothing; intended |
| Contents of one object handed to JS: 16 MiB | heap and CPU slice; a tool result is cut at 256 KiB anyway | not worth removing |
| A push that sends more than about 32 MiB is refused with a message | the pack is built in JS and `fetch` takes a whole body | writing the pack in Rust and streaming the body (follow-up) |
| `status`, `add`, `commit`, `merge` above about 100,000 files are refused (to be measured) | JS holds the index | doing them in Rust (follow-up) |
| Checkout memory: a few hundred bytes a file (estimate) | the index is held in memory in Rust | streaming the index; no known need |
| `/shared` folders: 32 MiB download, 16 MiB a file | not on our disk | clone into `/files` or `/workspace` |
| Skills: the skill's own size, and 10 minutes | section 2, decision 5 | — |

Unchanged and not size limits: submodules are not fetched, Git LFS files arrive as pointer files, and SHA-256
repositories are not supported.

## 5. Release

**It fits 2.5.0 if the release can wait about a day.** The work is a few hours of agent time (section 6), it starts after
pid-fics A1 and A2 merge, and most other 2.5.0 work is done. The extra time is for review: this is new code that reads
hostile data in the core and writes in the user's work folders, so it should not be rushed into a release candidate.

Waiting for 2.6.0 costs the user nothing but the wait. The new host functions raise `INTERFACE_VERSION`, but a newer
interface does not by itself stop the user's code changes from carrying over (`core/pidroid-core/src/jsbuild/reconcile.rs`),
and no stored format changes.

If 2.5.0 must ship sooner, ship Tasks 1 and 2, the 60 s silence limit and a 32 MiB download message in it. Packs up to
about 30 MiB then work, larger ones fail with a message, and a checkout of thousands of files can still restart the
runtime.

## 6. Tasks

| Task | Needs | Agent time (estimate) |
|---|---|---|
| 1. Boundary and listener fixes | — | 30 min |
| 2. isomorphic-git 1.46.0 | — | 20 min |
| 3. `gitpack`: receive, index, read, hash | — | 90 min |
| 4. Checkout in Rust | 3's `Store` interface | 75 min |
| 5. Host functions and `pidroid:git` | 3, 4 interfaces; pid-fics A1 and A2 merged | 60 min |
| 6. The git tool, Add from git, source-edit | 1, 2, 5 | 75 min |
| 7. Many files in JS, and push refusal | 6 | 45 min |
| 8. Emulator, real server, docs, tickets | all | 60 min |

About 7.5 hours of agent work with reviews on top. **In parallel:** 1, 2 and 3 at once; 4 once 3's types compile; 5's
module and types beside 4. Elapsed about 5 hours. The times are estimates, not measured.

**Conflicts:** pid-fics is adding `pidroid:*` modules and moving `iso-fs.ts`, and will touch the imports of
`builtins/git/index.ts`, `build-config.json` and `modules.d.ts`. Tasks 5 and 6 start after its A1 and A2 merge.

### Global constraints

- `gitpack` has `#![forbid(unsafe_code)]`, never depends on `pidroid-core`, and is Rust with no new third-party crate.
- Buffers are 64 KiB; `HELD_BYTES` 32 MiB; `IN_MEMORY_OBJECT` 1 MiB; `TABLE_IN_MEMORY` 1,000,000 objects;
  `RESERVE_BYTES` 32 MiB; `IDLE` 60 s; `MAX_TO_JS` 16 MiB.
- No declared size is trusted for an allocation. No recursion over deltas or trees.
- No git word in `egress`, `broker` or `vfs`.
- Comments describe the code as it is, without ticket numbers.

### Task 1: Boundary and listener fixes (pid-6o70)

**Files:** `runtime-js/src/boundary.ts`, `runtime-js/test/boundary.test.mjs`, `core/runtime/src/shims/globals.js` and
its tests.

- [ ] Failing test `a Buffer crosses as its bytes, without toJSON`:

```js
const b = Buffer.from([1, 2, 3]).subarray(1);
b.toJSON = () => assert.fail("toJSON expands every byte");
const u8 = new Uint8Array([9]);
const [json, bufs] = encode({ a: { d: b }, l: [b], z: u8 });
assert.equal(json, '{"a":{"d":{"$buf":0}},"l":[{"$buf":1}],"z":{"$buf":2}}');
assert.deepEqual([...bufs[0]], [2, 3]);
assert.equal(bufs[2], u8);
```

- [ ] The replacer sees a container before its children: return it with each `Uint8Array` child that has a `toJSON`
  replaced by `new Uint8Array(c.buffer, c.byteOffset, c.byteLength)`. Copy the container only then. Say why in a
  comment.
- [ ] `addEventListener` and `removeEventListener` find a listener without scanning (a map by listener and capture), and
  keep order, `once` and removal during dispatch. Test: 20,000 listeners on one signal add and remove within one slice.
- [ ] Commit. This can merge alone.

### Task 2: isomorphic-git 1.46.0 (pid-7n1o)

- [ ] Pin 1.46.0 in `package.json` and the lock; the three texts `build-config.json` patches still occur once each.
- [ ] The JS tests `git`, `git-http`, `git-fs`, `skill-source` and `source-edit`, and Rust `git_tool` and `skills_git`,
  pass. Update version comments and `docs/agent-memory/dependency-patches.md`. Commit. This can merge alone.

### Task 3: The `gitpack` crate

**Files:** `core/gitpack/{Cargo.toml,src/{lib,stream,delta,spill,table,receive,index,store,hash}.rs}`,
`core/Cargo.toml`; tests in `core/gitpack/tests/`.

**Produces:**

```rust
pub trait Watch: Sync { fn stopped(&self) -> bool; fn progress(&self, phase: Phase, done: u64, total: Option<u64>); }
pub struct Limits { pub held: usize, pub in_memory: usize, pub table: usize, pub reserve: u64 }
pub struct Received { pub preamble: Vec<u8>, pub pack: Option<Oid>, pub objects: u32 }
pub fn receive(body: impl Read, git_dir: &Path, l: &Limits, w: &dyn Watch) -> Result<Received, Error>;
pub struct Store; // open(git_dir), header(oid) -> (Kind, u64), read(oid, max), write_to(oid, &mut dyn Write, w), expand(prefix)
pub fn hash_file(path: &Path, store_in: Option<&Path>, w: &dyn Watch) -> Result<(Oid, u64), Error>;
pub enum Error { Full { needed: Option<u64>, free: u64 }, Stopped, TooLarge { size: u64 }, Missing(Oid), Bad(&'static str), Io(io::Error) }
```

- [ ] **Against real git** (tests make repositories with the `git` binary): the `.idx` equals `git index-pack`'s for a
  small repository, large files with deltas, `REF_DELTA` packs (`pack-objects` without `--delta-base-offset`), an
  annotated tag and an empty pack; every object reads back with its hash. Offsets over 2 GiB: a unit test of the index
  writer with made-up offsets. Repeated objects: compare the set of entries, not their order.
- [ ] **Tables on disk** give the same index as in memory: run each case again with `table: 10`.
- [ ] **Sideband:** progress is reported, an error line becomes the error, lines before the pack come back unchanged,
  and packets split at every byte position give the same result.
- [ ] **Hostile:** the branching tree from section 1 (built in the test), a 300,000-delta chain, 1,000,000 one-byte
  copies, sizes that lie either way, copies past the base, a base that is missing or points forward, a cut stream, a
  wrong checksum, and a proptest that damages packs and then corrects the checksum. Each returns `Err` or a valid index,
  with no panic.
- [ ] **Memory:** a test binary receives a 300 MB file, B's shape and the branching tree; `VmHWM` stays under 80 MiB.
- [ ] **Full storage** (free space injected) and **Stop** at each phase leave no `tmp_*` file. A new receive removes
  `tmp_*` files left by a killed process, unless another receive in this process owns them.
- [ ] Clippy, `cargo deny`, and a `crate_rules.rs` test that `gitpack` does not depend on `pidroid-core`. Commit.

### Task 4: Checkout

**Files:** `core/pidroid-core/src/git_store/checkout.rs`, tests beside it.

**Produces:** `checkout(repo: &Path, work: &Path, commit: Oid, o: &Options, w) -> Result<Outcome, Failure>` with
`Options { force, filepaths, dry_run }`, `Outcome { written, removed, skipped: Vec<String> }` and
`Failure::Conflicts(Vec<String>)`.

- [ ] **The same as isomorphic-git:** a table of cases (new, changed, deleted, file to folder and back, untracked in the
  way, staged only, `filepaths`, `force`, `dryRun`, unmerged index, an executable, a link, a submodule) run through
  isomorphic-git in Node and through this on two copies. Files, index entries and conflicts match. Read its `analyze`
  first, and write down any difference kept on purpose.
- [ ] After a checkout, isomorphic-git's `status` finds every file unmodified by its stat alone.
- [ ] Paths: `..`, `.git` in any case, absolute, a link in the way, two names for one file, over 255 bytes.
- [ ] Not enough space is refused before the first write, with both numbers. Space running out half way, an I/O error,
  and Stop leave the old index, and a second forced checkout completes.
- [ ] 100,000 files check out; record time and memory. Commit.

### Task 5: Host functions and `pidroid:git`

**Files:** `core/pidroid-core/src/git_store/mod.rs`, `src/egress/mod.rs` (`take_body(id)`), `src/agent.rs` (one line),
`tests/{git_store.rs,interface.pin,host_functions.txt}`; `runtime-js/src/pidroid/git.ts`, `modules.d.ts`,
`build-config.json`, `src/interface-version.ts`, `core/runtime/src/bundle.rs`, the extension guide in `agent-docs/`.

**Produces**, for every extension:

```ts
receive(response: Response, gitdir: string, on: { signal; progress? }): Promise<{ preamble: Uint8Array; pack?: string }>;
readObject(gitdir, oid, on): Promise<{ type; object: Uint8Array }>;   // refuses over 16 MiB, naming the size
hasObject(gitdir, oid, on): Promise<boolean>;  expandOid(gitdir, prefix, on): Promise<string[]>;
objectSizes(gitdir, oids, on): Promise<number[]>;
hashFile(path, on: { signal; storeIn?: string }): Promise<string>;
checkout(dir, gitdir, commit, options, on): Promise<{ skipped: string[] }>;
```

- [ ] Each call is checked by the broker for its lease; without a grant or a call it is refused. A read grant does not
  allow `receive` or `checkout`. `/shared` is `not_supported`.
- [ ] A body is taken once; a second use, a model or MCP body, and an unknown id are refused.
- [ ] 60 s of silence fails (a short limit in the test); a slow body does not. Stop ends a call within a second in
  each phase and closes the connection.
- [ ] Ending the runtime ends its jobs. A panic in `gitpack` is an error, and the next call works.
- [ ] Bump `INTERFACE_VERSION` and the pin. Commit.

### Task 6: The git tool, Add from git and source-edit

**Files:** `runtime-js/src/builtins/git/{index,http,fs}.ts`, `src/skill-source.ts`, `src/core/source-edit/index.ts`,
`src/iso-fs.ts`, `build-config.json`; `core/pidroid-core/tests/{git_tool.rs,skills_git.rs,fixtures/git_server.mjs}`.

- [ ] `http.ts`: an upload-pack `POST` answered 2xx goes to `receive`, and the client returns the preamble and an empty
  pack. The 60 s limit also covers bodies still read in JS (the ref advertisement). Push is not touched.
- [ ] Patches of isomorphic-git, each a line at the top of the function that uses the `fs` object's own method when it
  has one: `_readObject`, `hasObject`, `expandOidPacked`, the work folder part of `_checkout` (so `clone`, `pull` and
  `checkout` all use it), the file read in `add`, and `GitWalkerFs.oid`. The build fails if a text moves.
- [ ] `undoableFetch` counts a fetch as complete when refs are written after a received pack; a failure before that puts
  refs and `shallow` back. The tool puts the pack's name back into `fetch`'s result.
- [ ] The unfinished-clone file. A failed or stopped clone leaves nothing.
- [ ] `/shared`: the JS path, with `nonBlocking: true` and the 32 MiB message.
- [ ] Add from git: no response cap; 10 minutes, in the message. Raise `CALL_TIMEOUT` in `skill_fetch.rs` to match.
- [ ] **Tests:** clone, fetch, deepen, pull and checkout of a 60 MiB file, 120 files of 8 MiB, 10,000 files and the
  hostile packs, with the default 2 s slice and 256 MiB heap; the next call in the same agent works. The approval tests
  for fetch, push and force push pass **unchanged**. A repository made by 2.4.0's code works. Commit.

### Task 7: Many files, and pushes that are too large

- [ ] Pauses in `GitIndex.fromBuffer` and `toObject`. Check in the same step as the work: `while (due()) await
  pause();`. A helper that checks first and returns a promise lets every waiting reader run at once and uses up the
  slice.
- [ ] `statusMatrix` compares at most 64 files at a time.
- [ ] Measure `status`, `statusMatrix`, `add` and `commit` at 10,000, 50,000 and 100,000 files; set the refusal below
  the first failure: "This repository has N files. PiDroid can clone and check it out, but `<op>` works up to M."
- [ ] Before packing for a push, add up `objectSizes`; over the limit, refuse and name the largest file. Commit.

### Task 8: Check it

- [ ] `scripts/pr-checks.sh`. Record the APK's size before and after.
- [ ] On a run.cloud emulator with the dev variant (`docs/agent-memory/real-network-apk.md`): a public repository with a
  file well over 16 MiB from the real GitHub; `log`, edit, `commit` and `checkout` in it; a clone larger than free
  storage, then a message in another conversation; a hostile pack; Stop half way; progress on the row, which needs a
  check that the row shows it. Screenshots for product review.
- [ ] One owner check for the release list: clone a large repository on the phone and note the time.
- [ ] `docs/release/known-limits.md`: the push limit, if product review thinks it would surprise. The skills-from-git
  plan: a note that decision 1 here replaces its ruling.
- [ ] Tickets: close pid-5sk5, pid-6o70, pid-1nox, pid-tuoh and pid-7n1o. pid-zupe: retry the full fetch and close it.
  pid-ep7e and pid-ejl9: note that packs no longer inflate in JS. New: large pushes; `status` and `commit` in Rust.

## 7. Review focus

- A delta tree cannot hold more than 32 MiB in memory, whatever its shape. → Task 3
- No grant for fetching lets a call write outside its folder, and push still asks. → Tasks 5, 6
- Checkout never overwrites a changed file unless forced. → Task 4
- A failure or a kill at any point leaves the repository as it was, or no folder. → Tasks 3, 4, 6
- Storage full: the databases still write. → Tasks 3, 8
