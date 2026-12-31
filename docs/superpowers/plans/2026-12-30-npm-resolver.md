# Resolving an extension's packages on the phone (pid-vdfw, pid-o3g1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development or
> superpowers:executing-plans. Tests first, one commit per task, steps use checkboxes.

**Goal:** The assistant writes an extension with a new npm dependency, and the user installs it with at most two
answers: one to look the packages up on npm, one to install.

**Architecture:** A new converter op runs `deno_npm` over a `package.json` and the documents the core gives it, and
answers with an npm lock or the names it still lacks. `jsbuild::packages` feeds it: first from the stored packages
with no network, then from `registry.npmjs.org` under the proposing call's permission. `ext_propose` writes the lock
into the staged snapshot; from there the loader's flow (`docs/superpowers/plans/2026-12-30-npm-loader.md`) is used
unchanged.

**Tech Stack:** Rust, `deno_npm` 0.74.0 (latest on crates.io on 2026-12-30; it pins `deno_semver` 0.10.2, ours),
the converter, Flutter (approval card).

**Spec:** `docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md` sections 3, 4.2, 4.3, 5.1 to 5.4, and
both amendments at its end. The architect's limits amendment (registry documents stream to staging) is in it. Spike:
`docs/superpowers/spikes/2026-12-28-npm-packages.md`; its code (project files, `spikes/pid-98fe-spike-code.patch`,
`convert/src/spike.rs`: `resolve`, `layout`, `Registry`) is a reference, do not apply it. Product requirements: the
2026-12-28 note on pid-8far, 2 to 4 and 8.

Base: `main` at 037cd703 (PR 466). A change of the install failure wording is in progress on
`claude/npm-card-retry` (pid-gci3): rebase over it if it merges first.

**Reviewed:** the architect answered yes with changes (project files,
`architecture/review-2.6.0/npm-resolver-plan-architect-review.md`), and the product manager answered the product
questions. Both are folded in; see "Answers" at the end.

## Global constraints

- Rust is the only boundary. Registry documents, stored `package.json` files and everything the converter returns are
  hostile. The core parses no registry document and no package's `package.json`; it parses the converter's answer and
  checks it.
- Every package name is checked (`name_ok`) before it is part of an address.
- Only `https://registry.npmjs.org`. No redirects followed. Install scripts never run.
- A shared package (`ext::bundle::shared_packages`) is never looked up, locked by entry or downloaded.
- The verb is `read` on `/net/…`. No new verb, grant kind, host function, permission behaviour or `pidroid:*` export.
- A lasting Allow of the look-up lets later look-ups run unasked. It lets nothing else read a package's document.
- At most two answers per install: the look-up card, then the install card. None of either when the grant or the
  packages are already there.
- Offline (owner decision 34): with every package stored, propose and install use no network and raise no card but the
  install card.
- No limit on the number of packages or the size of a document. Limits: free storage keeping `RESERVE_BYTES`,
  `STALL` (60 s without a byte), the converter's memory, Stop, and `RESOLVE_MAX_OUTPUT` (8 MiB) on the converter's
  answer, which the app holds whole; it goes into the limits table with `FETCHES`.
- The install uses exactly the staged lock. Nothing is resolved after the card.
- `jsbuild::packages` names no extension (owner decision 35). Comments describe the code; no plan or task numbers.
- Cloud sessions: `docs/agent-memory/cloud-toolchain.md`, `cloud-disk.md`, `feature-gated-tests.md`,
  `commits-and-generated-code.md`, `rustfmt-hidden-modules.md`, `prefilled-base-cache.md`.

## Review Focus

1. A draft copied by `edit_extension` (it holds the old lock) whose `dependencies` the assistant then changed: it is
   resolved again, not refused, and the untouched packages keep their versions. Tasks 6, 10.
2. Stop while the look-up card waits, or during the fetches: the card goes, no request follows, nothing is staged,
   nothing stays in `packages/staging/`. Task 10.
3. No connection with a package that is not stored: a plain sentence naming it, the draft untouched, no half
   proposal. Task 10.
4. A registry document that asks for a name such as `../../x`, or a tarball at another host: refused before any
   request or download. Tasks 8, 10.
5. A dependency cycle with two versions of each member: no `node_modules` tree holds it, so the layout ends with a
   refusal (a package three times inside itself). A cycle a tree can hold is laid out. Task 5.

## Decisions this plan makes

| # | Question | Decision |
|---|---|---|
| R1 | What does the look-up's card grant? An Allow of a request on a whole origin mints an exact grant on the origin path, which covers no document. | The look-up files a request of its own, held under `package-store`, which only Rust can make. Its grant is pinned to that request, so it covers no page; only `ext::lookup` takes it as permission, and fetches under user jobs over exactly the addresses it asks for (Task 1). |
| R2 | Where does the look-up card say what it looks up? | A list of Rust-written lines on the approval, `note`, a new column of `approvals` (Task 2). |
| R3 | How is the converter given documents? | `Op::Resolve`, streamed records in, one JSON answer out. Each round sends all documents again; the converter parses one at a time and keeps only the parsed fields, so nothing is re-sent to the core or held raw. |
| R4 | When is a draft's lock used as it is? | When its root entry asks for what `package.json` asks. Otherwise it is resolved again, starting from that lock. |
| R5 | How does the user update packages (requirement 11)? Stored-first alone never finds a newer version. | `propose_extension` takes `latestPackages: true`: the draft's lock and the stored packages are not used to choose. |
| R6 | Which packages get a size and date? | Those not stored: one `Range: bytes=0-0` request each. A failed one fails the look-up, so a card never guesses a size. |
| R7 | "Published in the last few days" | 7 days (`RECENT_DAYS`), from `Last-Modified`, said with "about". |
| R8 | Progress of the look-up | The tool shows one line before the call. A host function cannot report during it. |
| R9 | A lock over 512 KiB (the cap on an extension's file) | `package-lock.json` is free of that cap (it is never transpiled) and stays under the 2 MiB of a whole extension, refused with both numbers. |
| R10 | Requests in flight | 8 (`FETCHES`), unmeasured; it bounds sockets and documents being written. |
| R11 | The user's `overrides`, `devDependencies` | Not read. |

## New surface

For the PR description ("New surface" heading) and the project chat; the architect answers yes or no before the
merge.

- **A permission of the look-up's own:** `Request::package_look_up`, a `read` on `/net/https/org.npmjs.registry/`
  held under `package-store` (argument `heldBy`), which only Rust can make. Its grant covers no page, and an exact
  grant of that path from a page's card or a tool's does not permit a look-up; a grant of the whole registry does.
  Settings lists it as "Look up packages on npm".
- **Audit:** kind `PackageLookUp` (grant, approval, conversation, thread), one row for each permitted look-up.
- **Extension files:** `package-lock.json` at an extension's root may be over 512 KiB.
- **Stored formats:** `approvals.note` (JSON list of strings), `policy.db` schema version 23 (the next free number if
  another branch takes it); `registry` in the stored `ProposalCard`'s `packages`; registry documents as files under
  `packages/staging/`.
- **Converter:** op 6, `Resolve`; its records and `Resolved` answer in `pidroid-convert-wire`. A `Held` record names
  a package on the phone, whose version is preferred where the registry lists it with the same hash.
- **Network:** `GET /net/https/org.npmjs.registry/<name>` and ranged `GET` of tarballs under user jobs, after the
  permission; audit `ext: "package-store"`. A saved deny of the registry still refuses them.
- **Assistant tool:** `propose_extension` takes `latestPackages`.
- **Extension files:** PiDroid writes `package-lock.json` into a proposal.
- **Trusted screens:** note lines on an approval card; download size, recent, left out and install-script lines in the
  Packages section. **UI API:** `UiApproval.note`.
- **Dependencies:** `deno_npm` 0.74.0 (converter only; the spike measured +2.1 MB per ABI, about +0.7 MB in the
  APK), `httpdate` (already in the lock file).

Commitments that apply: OD-13, OD-34, OD-35, OD-36, OD-37, OD-40. Nearest existing mechanisms: `request_grant` asks
for a prefix but cannot wait inside another tool's call; `PrivateFetch::open_for_job` downloads tarballs but sends no
headers; `Op::Bundle` carries a tar with caps and returns built files, so resolving has its own op.

## File structure

| File (under `core/`) | Responsibility |
|---|---|
| `pidroid-core/src/broker/approvals.rs`, `card.rs` | the note, the Settings line of R1 |
| `convert-wire/src/resolve.rs` (new) | records and answer of `Op::Resolve` |
| `convert/src/resolve/{mod,registry,lock}.rs` (new) | run `deno_npm`; its registry over the records; write the lock with its layout |
| `pidroid-core/src/jsbuild/packages/resolve.rs` (new) | rounds: stored documents, fetched documents, the converter |
| `pidroid-core/src/jsbuild/packages/facts.rs` (new) | size and date of a tarball |
| `pidroid-core/src/ext/lookup.rs` (new) | a draft in, a locked snapshot and the registry facts out, with the permission and Stop |

---

### Task 1: What an Allow of the look-up grants

**Files:** modify `pidroid-core/src/broker/card.rs` (`grant_line`, the `Root::Net` arm); tests in `tests/approvals.rs`.

- [ ] **Step 1: failing tests**
  - `an_allowed_look_up_covers_no_package`: file `Request::net_origin(Verb::Read, "https://registry.npmjs.org")` on a
    live call; for each of `Once`, `Conversation`, `Always`, `Allow`; then `Request::net("GET", ".../yaml")` and a
    tarball address are not allowed under that call or a later one, and the look-up's request is (by the lasting
    scopes, in a later call).
  - `settings_says_what_an_allowed_look_up_is`: the lasting grant's line is `Look up packages on npm`; a grant on a
    page of the registry or on another site's root reads as it does today.
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --features test-hooks approvals` fails.
- [ ] **Step 3:** in the `Root::Net` arm: an exact `read` on the registry's origin path is "Look up packages on npm"
  (with `Deny` and `Ask` as the other lines have them).
- [ ] **Step 4:** passes.
- [ ] **Step 5:** commit `Permissions: name the grant that allows package look-ups`.

### Task 2: An approval can carry Rust's own note

**Files:** modify `policy/schema.rs`, `broker/mod.rs` (`CardExtras`), `broker/approvals.rs` (`insert_approval`,
`pending`), `ui/inbox.rs`, `ui/api/types.rs`, `ui/lib/trusted/approval_card.dart`, generated bridge,
`export/compose.rs` if it lists `approvals` columns; tests `policy/schema.rs`, `tests/approvals.rs`,
`ui/test/approval_card_test.dart`.

**Produces:** `CardExtras { choices, pub note: Vec<String> }`, `PendingApproval.note: Vec<String>`,
`UiApproval.note: Vec<String>`; `VERSION` 23 with `ALTER TABLE approvals ADD COLUMN note TEXT;` in `SINCE_2_5_0`.

- [ ] **Step 1: failing tests:** 2.5.0 data migrates with `note` null; a filed approval with two note lines returns
  them from `pending()`; the widget shows both lines under the request line, before the buttons, with no tap, and a
  changed note changes `ApprovalCard.contentKey`.
- [ ] **Step 2:** fails. **Step 3:** implement; the lines are plain text in the card's own style (not the
  `agent_says` quote). Regenerate the bridge.
- [ ] **Step 4:** `cargo nextest run -p pidroid-core --features test-hooks schema approvals`, `flutter test`.
- [ ] **Step 5:** commit `Approvals: a note Rust writes on a card`.

Only Rust writes the note. The bug report leaves it out, as it does the rest of a card's text.

### Task 3: The converter's resolve op

**Files:** create `convert-wire/src/resolve.rs`, `convert/src/resolve/mod.rs`; modify `convert-wire/src/lib.rs`
(`Op`), `convert/src/lib.rs` (`max_input`, `run`, `run_stream`, `set_up`, `child_main` usage), `convert/src/memory.rs`
(`limit_op`), `core/Cargo.toml`, `convert/Cargo.toml`.

**Produces:**

```rust
// Op
Resolve { memory: u64 }          // code 6, name "resolve", params [memory]
// convert-wire::resolve
pub enum ResolveRecord {
    Root(Vec<u8>),                                        // the consumer's package.json
    Shared { name: String, version: String },
    Previous(Vec<u8>),                                    // a lock to start from
    Document { name: String, body: Vec<u8> },             // the registry's abbreviated document
    NotFound { name: String },
    Stored { integrity: String, package_json: Vec<u8> },  // a package on the phone
    End,
}
pub fn write_resolve_record(w: &mut impl Write, r: &ResolveRecord) -> io::Result<()>;
pub fn read_resolve_record(r: &mut impl Read) -> io::Result<ResolveRecord>;
pub const RESOLVE_MAX_OUTPUT: usize = 8 << 20;            // protects the app's memory from the answer
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub enum Resolved { Lock(String), Missing(Vec<String>), Refused(String) }
pub fn decode_resolved(bytes: Vec<u8>) -> Result<Resolved, WireError>;   // JSON, then COMPLETE
```

A record is a tag byte, a u32-length name (empty where unused) and a u64-length body; `body` is read as it comes,
never allocated from the stated length. `run_stream` handles `Resolve` like `Unpack`: before the input is held.

- [ ] **Step 1: failing tests:** every record round-trips; a cut record is an error; `decode_resolved` without
  `COMPLETE` is `Incomplete`; `Op::decode` of `encode` gives `Resolve`; `set_up` failing for `Resolve` writes
  `Resolved::Refused(why)`.
- [ ] **Step 2:** `cargo nextest run -p pidroid-convert-wire -p pidroid-convert` fails.
- [ ] **Step 3:** implement with `convert/src/resolve/mod.rs` `pub fn resolve(input: impl Read, out: &mut impl Write)`
  that reads to `End` and answers `Refused("not implemented")`. `limit_op` gets
  `Op::Resolve { memory } if memory > 0`. Kotlin needs no change (`ConvertNative.stream` takes any op).
- [ ] **Step 4:** passes. **Step 5:** commit `Converter: a resolve op`.

### Task 4: Resolve with `deno_npm`

**Files:** create `convert/src/resolve/registry.rs`; modify `resolve/mod.rs`, `convert/Cargo.toml`
(`deno_npm = "=0.74.0"`, `async-trait`, `futures`, `deno_semver`); test `convert/tests/resolve.rs`.

**Consumes:** Task 3. **Produces:** `resolve` answering `Missing` (sorted, each name once) until the records
suffice, else `Refused` or a lock (its content is Task 5; here `Lock` holds `packages[""]` only).

Rules:
- Roots: the root `package.json`'s `dependencies`, `optionalDependencies`, and `peerDependencies` not in the first
  two. `devDependencies` and `overrides` are not read.
- A shared name is a root at its running version, has a made-up document (that version only, no dependencies, not
  from the records) and an npm override pinning it (`NpmOverrides::from_value`, `NpmVersionResolver.overrides`).
- `npm:target@range` asks for `target`; the lock's root keeps the alias.
- `NotFound` is `PackageNotExists`: `Refused("<name> is not on npm.")`. A name with no record is collected into
  `Missing`. A document whose `name` is another is `Refused`.
- `Stored` records are merged by name into one document per package: each version with the `package.json`'s
  `dependencies`, `peerDependencies`, `peerDependenciesMeta`, `optionalDependencies`, `os`, `cpu`,
  `dist {integrity, tarball: the registry's canonical address}`; `latest` is the highest. A `Document` for a name
  replaces the stored one.
- A version nothing satisfies: `Refused` naming the package and range.
- A chosen version with `bundleDependencies` or `bundledDependencies`:
  `Refused("<name> carries its own copies of other packages, which the card could not show.")`
- `newest_dependency_date_options` and `trust_policy` stay default (they need the full documents).

- [ ] **Step 1: failing tests** (records built in code): `yaml` with no document is `Missing(["yaml"])`; with it a
  lock; `^1` picks the highest 1.x; a two-level tree takes two rounds; `npm:` alias; a shared dependency of a package
  at another version still resolves and is not asked for; `NotFound`; wrong `name`; no match; bundled; `Stored` only,
  satisfied and not satisfied; deeply nested JSON and wrong types are `Refused`, not a crash.
- [ ] **Step 2:** `cargo nextest run -p pidroid-convert --test resolve` fails.
- [ ] **Step 3:** implement with `NpmResolutionSnapshot::new(Default::default()).add_pkg_reqs` (`should_dedup:
  true`). Missing names win over errors: if any were collected, answer `Missing`.
- [ ] **Step 4:** passes; `cargo check -p pidroid-convert --target aarch64-linux-android` and `cargo deny check`.
- [ ] **Step 5:** commit `Converter: resolve with deno_npm`.

### Task 5: Write the lock

**Files:** create `convert/src/resolve/lock.rs`; test in `convert/tests/resolve.rs` and
`pidroid-core/tests/packages.rs`.

**Consumes:** Task 4's snapshot. **Produces:** `Resolved::Lock` text: `name`, `version`, `lockfileVersion: 3`,
`requires: true`, `packages`. `packages[""]` holds the three dependency maps of `package.json`, equal as maps
(`Lock::parse` compares them). Each `node_modules/…` entry: `name` (only for an alias), `version`, `resolved`,
`integrity`, the three maps and `peerDependenciesMeta` as the registry declares them, `optional`, `os`, `cpu`,
`hasInstallScript`. Shared packages have no entry. Two-space indented, keys sorted.

Layout, breadth first from the root's dependencies: for a dependency `alias -> id` of the package at place `from`,
look from `from` upwards for `alias` as Node does; the same id there: nothing to do; another id found: put it at
`from/node_modules/alias`; none found: put it at `node_modules/alias`. Each newly placed package is queued. Root
dependencies are placed first. `optional` marks an entry that no chain of required dependencies from a required root
reaches.

- [ ] **Step 1: failing tests:** versions nested as above; a peer resolves to the copy its dependent's parent sees;
  the cycle `a@1 -> b@1 -> a@2 -> b@2 -> a@1` is refused, as no tree holds it; for every entry, Node resolution of each dependency from its
  place gives the chosen version; `optional` with `os`. In `tests/packages.rs`: the answer for a fixture passes
  `Lock::parse`; one whose package depends on `file:../x` is refused by it (the entry keeps the declared range,
  `deno_npm` drops it from the graph).
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes.
- [ ] **Step 5:** commit `Converter: write an npm lock`.

### Task 6: Start from the draft's lock

**Files:** modify `convert/src/resolve/{mod,lock}.rs`; modify `pidroid-core/src/jsbuild/packages/npm_lock.rs`.

**Produces:** `pub fn made_from(lock_json: &[u8], declared: &Declared) -> bool` (the root entry's three maps equal
`declared`; `false` for anything unreadable). In the converter, a `Previous` record seeds the resolution: a
`SerializedNpmResolutionSnapshot` built from the lock's entries (id `name@version`, each dependency resolved from its
place), with `root_packages` only for roots whose range is the same as in the previous lock's root, then
`into_valid()`. A `Previous` that does not give a valid snapshot is ignored.

- [ ] **Step 1: failing tests:** previous lock at `a 1.0.0`, documents also offer `a 1.1.0`, `package.json` adds `b`:
  `a` stays at 1.0.0; raising `a`'s range to `^1.1` moves it; a removed dependency leaves no entry; garbage as
  `Previous` resolves as without it; `made_from` true and false.
- [ ] **Step 2:** fails. **Step 3:** implement. If `deno_npm` 0.74.0 does not keep a seeded version, stop and report.
- [ ] **Step 4:** passes. **Step 5:** commit `Packages: resolve from the previous lock`.

### Task 7: Resolve from the stored packages

**Files:** create `pidroid-core/src/jsbuild/packages/resolve.rs`; modify `packages/{mod,store}.rs`, `convert.rs`.

**Produces:**

```rust
// store.rs
pub struct StoredPackage { pub name, pub version, pub files, pub bytes, pub integrity: Integrity }
impl Integrity { pub fn from_hex(hex: &str) -> Option<Self>; pub fn sri(&self) -> String; }
// convert.rs: under the free-memory limit and the one-build turn, like a build; no refusal up front
pub(crate) fn resolve(converter: &dyn Converter, input: Box<dyn Read + Send>, stop: &AtomicBool)
    -> Result<Resolved, ResolveError>;
// packages/resolve.rs
pub struct Wanted<'a> {
    pub package_json: &'a [u8],
    pub shared: &'a BTreeMap<String, String>,   // name -> running version
    pub previous: Option<&'a [u8]>,
}
pub enum ResolveError { Refused(String), Offline(String), Blocked, StorageFull, Memory, Stopped, Failed(String) }
/// The lock, from stored packages alone; `None` when they are not enough. Blocking.
pub fn resolve_stored(store: &PackageStore, converter: &dyn Converter, wanted: &Wanted<'_>,
    stop: &AtomicBool) -> Result<Option<String>, ResolveError>;
```

`shared` holds the names of `ext::bundle::shared_packages` that have a running version
(`proposal::running_versions`). `Display`: `Memory` is "These packages' listings need more memory than this phone has free.". The input is a
`Read` over the records that opens each stored `package.json` as it is reached; nothing is collected first.
`Missing` and `Refused` from a stored-only pass both give `None`.

- [ ] **Step 1: failing tests** in `tests/packages.rs` (`ChildRunner`, packages added from `MockRegistry`): the lock
  for a stored set passes `Lock::parse` and `build`; a set lacking one gives `None`; no request reaches the registry;
  a converter with 1 MB free is `Memory`; a set stop flag is `Stopped`.
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes. **Step 5:** commit
  `Packages: resolve from the store`.

### Task 8: Resolve from the registry

**Files:** modify `packages/{resolve,fetch,mod}.rs`, `egress/mod.rs`, `core/test-support/src/registry.rs`.

**Produces:**

```rust
// egress: `open_for_job` becomes a call of this with no headers
pub async fn open_package(&self, lease: &str, url: &str, headers: Vec<(String, String)>)
    -> Result<FetchHead, EgressError>;
// fetch.rs: `Ok(false)` for 404
pub(super) async fn document(fetch: &PrivateFetch, lease: &str, name: &str, to: &Path, disk: &DiskSpace)
    -> Result<bool, Reason>;
// resolve.rs
pub const FETCHES: usize = 8;
pub async fn resolve_registry(store: &Arc<PackageStore>, env: &FetchEnv, wanted: &Wanted<'_>)
    -> Result<String, ResolveError>;
```

`document` GETs `<REGISTRY>/<name>` with `Accept: application/vnd.npm.install-v1+json`, streams to the new file
`to`, claims each piece from `disk`, and fails after `STALL` without a byte. `resolve_registry` keeps the documents
in one `store.staging()` folder, one file each; a round asks the converter, then fetches the `Missing` names,
`FETCHES` at a time, until the answer is not `Missing`. A name that fails `name_ok`, or is asked for again after it
was fetched, is `Refused`. Dropping the future ends the requests and the converter (`StopOnDrop`) and removes the
folder. `Reason::Offline`, `Stalled` map to `Offline`, `Blocked` to `Blocked`. Each round's requests run under a
`Broker::user_job` over exactly that round's addresses, so no lease outlasts its round and a saved deny refuses it.
`FETCHES` goes into the table of `docs/superpowers/specs/2026-12-29-limits-from-the-environment.md`: it bounds sockets
and documents being written, and is unmeasured.

- [ ] **Step 1: failing tests**: a saved deny of the registry is `Blocked` with no request; two rounds give a lock; a scoped name is asked at `/@s/n`; 404 is `Refused("x is not on npm.")`; a document naming
  `../../x` as a dependency is refused and no such path is requested; a stalled document with a short stall is
  `Offline`; no storage is `StorageFull`; a dropped future leaves `staging/` empty.
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes. **Step 5:** commit
  `Packages: resolve from the registry`.

### Task 9: Sizes, dates and the card

**Files:** create `packages/facts.rs`; modify `packages/{summary,npm_lock,mod}.rs`, `ext/proposal.rs`,
`ext/review.rs` (`build_card`), `ui/review.rs` (`packages_section`), `test-support/src/registry.rs`.

**Produces:**

```rust
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct RegistryFact { pub bytes: u64, pub modified_ms: Option<u64> }
pub type Facts = BTreeMap<String /* name@version */, RegistryFact>;
pub async fn registry_facts(env: &FetchEnv, entries: &[CheckedEntry]) -> Result<Facts, ResolveError>;
pub const RECENT_DAYS: u64 = 7;
// PackagesSummary gains, all `#[serde(default)]`:
pub registry: Facts, pub download_bytes: u64, pub unsized_count: usize
// summarize(declared, lock, previous, store, running, facts: &Facts, now_ms: u64)
// npm_lock: LockedPackage gains `install_script: bool`, Lock gains `left_out: Vec<String>` (skipped os/cpu names)
// proposal.rs: `card(store, snap, facts: &Facts)`
// test-support: Served::Ranged { body: Vec<u8>, last_modified: String }
//   (206 with Content-Range for a Range request, else 200)
```

One `GET` with `Range: bytes=0-0` per entry, `FETCHES` at a time, the body dropped: 206 gives the size after `/` in
`Content-Range`, 200 gives `Content-Length`; `Last-Modified` through `httpdate`. Any other outcome is an error. The
requests run under one user job over exactly the tarballs' addresses. A stored package gets no size and no date.
`RECENT_DAYS` goes into the limits table as a product number, not a limit.
`build_card` on a card built again passes the old card's `registry`.

Warning lines added to `PackagesSummary.warnings` (never folded):
- `<name> <version> was published about <n> days ago.` (`today` for 0)
- `Left out: <name>, a native build for another system.`
- `<name> has an install script. PiDroid does not run install scripts.`

Size line: `Download size: 1.2 MB.` for `to_download > 0` with every one sized; with `unsized_count > 0` the line
stays "not known yet for N packages."; all stored stays "Nothing to download.".

- [ ] **Step 1: failing tests:** facts from a ranged and a non-ranging server; 404 fails; summary sums only unstored;
  a date 2 days before `now_ms` warns and one 30 days old does not; the two other lines; a rebuilt card keeps the
  size with the registry stopped; section lines in `ui/review.rs`.
- [ ] **Step 2:** fails. **Step 3:** implement; sizes in the same units as `packages_section` uses now.
- [ ] **Step 4:** `cargo nextest run -p pidroid-core --features test-hooks packages review ext_propose`.
- [ ] **Step 5:** commit `Packages: size and date on the install card`.

### Task 10: Propose looks the packages up

**Files:** create `ext/lookup.rs`; modify `ext/proposal.rs` (`host_fn`, `ProposeArgs`), `ext/bundle.rs`,
`agent.rs` (give `host_fn` the broker and egress), `runtime-js/src/core/extension-install/index.ts`; tests
`tests/ext_packages.rs`, `runtime-js/test/`.

**Consumes:** `made_from`, `resolve_stored`, `resolve_registry`, `registry_facts`, `CardExtras.note`.

**Produces:**

```rust
pub(crate) struct LookUp { pub broker: Arc<Broker>, pub egress: Arc<Egress>, pub builds: BuildDeps }
pub(crate) struct Asked { pub call: Option<String>, pub abort: Option<String>, pub latest: bool }
/// Puts the lock into `snap` and returns what the registry said of the packages not stored. `Ok(empty)` for an
/// extension that needs none. The error is the tool's.
pub(crate) async fn look_up(deps: &LookUp, snap: &mut Snapshot, asked: Asked) -> Result<Facts, String>;
```

`ProposeArgs` gains `latest_packages: bool`
(`latestPackages`) and `abort_id: Option<String>`. `ext_propose` calls `look_up` after `read`, before
`test_proposal`, and passes the facts to the card.

Order in `look_up`:
1. No packages needed (`Declared::needs_packages`): nothing. Refuse sources other than the registry here
   (`check_sources`), before anything is sent.
2. The draft's lock is used when `!latest && made_from`. Else `resolve_stored` with the draft's lock as `previous`
   (both skipped for `latest`), else step 3.
3. Network is needed when there is no lock yet or an entry is not stored. Then `broker.ask_watching` for
   `Request::net_origin(Verb::Read, REGISTRY)`, ext `package-store`, note below, once; the card's line is
   "propose_extension wants to open a page on registry.npmjs.org". Then `resolve_registry` if there is no lock, then
   `registry_facts` for the unstored entries, each under its own user jobs, so a long look-up raises no second card.
   All of it in one `select!` with the call's abort (`broker.watch_abort`, registered again after the ask); an abort
   drops the work.
4. A lock that takes the extension over `MAX_TOTAL_BYTES` is refused:
   `The list of these packages is N KB, which takes the extension to M KB, and an extension is at most 2048 KB. Use
   fewer packages.` `ext::snapshot` holds `package-lock.json` at the root to the total alone, not to
   `MAX_FILE_BYTES`, for drafts and installed versions both.
5. `snap.files[LOCK_FILE] = lock`.

Note lines, made by one function (names and ranges through `proposal::clean`):
```
To list what <extension> needs, PiDroid looks up packages on npm: <name> <range>, <name> <range>.
Their names, and the names of the packages they need, go to npm. Nothing is installed yet.
If you allow this for the conversation or always, later look-ups on npm will not ask again.
```

Tool errors:
| Case | Text |
|---|---|
| Denied | `The user did not allow looking up packages on npm, so nothing was proposed.` |
| Offline | `<names> is not on this phone and npm could not be reached (<why>). Nothing was proposed. The draft is kept: propose it again when there is a connection.` |
| Refused | `These packages cannot be used: <why>` |
| Other | `The packages could not be looked up right now (<why>); propose again.` |

`<names>` are the declared names with no stored package. Tool side: `parameters` gains
`latestPackages: opt(bool({ description: "Take the newest versions the ranges allow from npm, to update packages." }))`;
when `package.json` has `dependencies`, the tool calls `api.details({ progress: "Checking the packages" }, context)`
first (one static line, with Stop working), and calls `hostCallUntil("ext_propose", …, context.signal)` (the signal as other host calls take it).

- [ ] **Step 1: failing tests** in `tests/ext_packages.rs` (App with `ScriptedServer`, `MockRegistry` serving
  documents and `Served::Ranged` tarballs):
  - `a_new_dependency_takes_two_answers`: one approval (its note names `yaml`), Allow once; one review card with the
    download size; Allow; the tool runs. No third ask at any point, and `package-lock.json` is among the installed
    files and not in the card's diff.
  - `stored_packages_need_one_answer_and_no_request`: registry stopped; no approval; tests ran on the card.
  - `a_denied_look_up_stages_nothing`; `offline_names_the_package_and_keeps_the_draft`.
  - `stop_during_the_look_up_cancels_the_card` and `..._during_the_fetches`: no approval pending, no further request,
    `staging/` empty, no review.
  - `a_changed_dependency_is_resolved_again_and_the_rest_stay`; `latest_packages_takes_the_newer_version`.
  - `a_matching_lock_with_unstored_packages_asks_once_for_sizes`.
  - `a_git_dependency_is_refused_before_any_request`.
  - Update the loader's test that expects "`package.json` asks for packages and there is no `package-lock.json`".
- [ ] **Step 2:** fails. **Step 3:** implement. `locked` keeps refusing a missing lock: staged files always hold one.
- [ ] **Step 4:** passes, with `ext_propose`, `app`, `interface_pin`; `npm test`, `npm run typecheck`,
  `npm run build` (then `prefilled-base-cache.md`).
- [ ] **Step 5:** commit `Extensions: look up packages when proposing`.

### Task 11: Tell the assistant

**Files:** modify `runtime-js/agent-docs/docs/extensions.md` ("npm packages"), the `propose_extension` description
in `extension-install/index.ts`.

- [ ] **Step 1:** rewrite the first paragraph of "npm packages": list packages in `dependencies`, do not write
  `package-lock.json`, `propose_extension` makes it; the user is asked before npm is contacted (once), then installs
  (once); packages already on the phone need no connection; `latestPackages: true` is how to update packages (the
  lock and the stored packages keep their versions otherwise), in both this document and the tool's description;
  after changing `dependencies` leave the old lock in place, it is redone; offline, a package not on the phone cannot
  be added, the draft stays. Keep the other bullets; add that a package with its own bundled copies, a `git:`,
  `file:` or URL dependency, or a native add-on is refused. Delete "You have no shell to run npm…".
- [ ] **Step 2:** `npm run build`; `cargo nextest run -p pidroid-core --features test-hooks docs`.
- [ ] **Step 3:** commit `Docs: adding npm packages to an extension`.

### Task 12: The real registry (pid-o3g1), review, PR

**Files:** tickets; screenshots in the project files under `pid-vdfw/`.

- [ ] **Step 1:** debug APK on a run.cloud emulator (`emulator-chat-reply.md`, `runcloud-emulators.md`; only the model
  is scripted, the registry is real). Record each result and time:
  1. A new extension with `yaml` and `@sindresorhus/is`: two answers; sizes on the card equal the tarballs'; its tool
     runs.
  2. Raise the range, propose with `latestPackages`: the card shows old → new; install; run.
  3. A large set (`@modelcontextprotocol/sdk`): the look-up's duration, rounds, data used, the converter's peak
     memory, and Stop in the middle once.
  4. Airplane mode: a second extension using `yaml` installs; one asking for `left-pad` says so.
  Confirm no emulator is left running.
- [ ] **Step 2:** `scripts/pr-checks.sh`.
- [ ] **Step 3:** fresh review against the spec, both amendments, `docs/architecture.md` and Review Focus.
- [ ] **Step 4:** PR with "New surface" above, `cargo deny check` and the size `deno_npm` adds. Tell the project chat
  the new surface; the release notes say what allowing look-ups covers. If the large set's look-up comes near ten
  minutes, note it. Close pid-vdfw and pid-o3g1 with the merge; note on pid-g9js that the
  store list tool and space in Settings are still to do (requirement 8's "the assistant can find out which those
  are").

## Answers

Architect:
1. A grant must cover what its card says, and should be usable by the look-up alone if the model allows it. It does:
   the exact grant the card already mints covers no package, and only the look-up reads it as permission (R1). No
   prefix grant, so no change to what any Allow grants.
2. The `note` column: yes. Only Rust writes it, names cleaned, in the card's content key, left out of the bug report.
3. Rounds that send every document again: yes. Task 12 records rounds and time.
4. `package-lock.json`: free of the 512 KiB cap on a file, under the 2 MiB total (R9).
5. A second card after ten minutes: acceptable, and it does not arise, since the look-up asks once and fetches under
   user jobs.

Product manager:
1. `latestPackages` is how to update packages, and the tool description and the documentation say so.
2. "About 7 days"; a stored package gets no date.
3. One static progress line, with Stop working.
4. With no connection and a package not stored there is no card to keep: the draft is kept and the assistant proposes
   again. The design records this as how requirement 8 is met.
5. The note's third line is "If you allow this for the conversation or always, later look-ups on npm will not ask
   again."

## Where the design does not hold

- **5.1 and R3, "the broker already grants as one answer":** an Allow of an origin request mints an exact grant, which
  covers no document, so the look-up fetches under user jobs once it is allowed (R1).
- **5.1, stored-first:** it can never pick a newer version, so requirement 11 has no path (R5).
- **5.1 and 4.3:** a lock that no longer matches `package.json` is normal for an edited draft, and the built loader
  refuses it (R4).
- **5.1 step 2, the card's text:** an approval card has no field for it, so it is stored surface (R2).
- **5.1, "shows progress":** a host function cannot report progress (R8).
- **4.2 and R2, unmet-peer diagnostics:** not needed for shared packages; the card compares every declared range
  itself.
- **Limits amendment:** "a registry document has no size limit" holds for documents, but the lock they give meets the
  512 KiB cap on an extension's file (R9).
