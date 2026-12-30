# Package store (pid-u2z3) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development or
> superpowers:executing-plans. Tests first, one commit per task, steps use checkboxes.

**Goal:** A core store of whole npm packages by integrity hash, filled by a checked, streaming download and unpack.

**Architecture:** A self-contained core unit, `core/pidroid-core/src/jsbuild/packages/`, takes checked lock entries,
downloads each tarball from `registry.npmjs.org` as a user job into a staging folder, has the isolated converter unpack
it as a stream, writes the files through one checked writer and renames the finished folder into the store. Nothing in
it knows an extension. Its first caller is pid-1l8y.

**Tech Stack:** Rust (`sha2`, `base64`, `semver`, `tar`, `flate2`, `rustix`), the converter (`pidroid-convert`,
Android `ConvertService`), Kotlin, run.cloud emulator.

**Spec:** `docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md` sections 3, 4.1, 5.2, 5.3, and its
last section, **Amendment, 2026-12-29 (limits)**, which wins over 5.2. Spike:
`docs/superpowers/spikes/2026-12-28-npm-packages.md`. The spike's code (project files,
`spikes/pid-98fe-spike-code.patch`) is reference only: do not apply it.

Base: this branch builds on PR 379 (the shared review). Nothing below touches the review; rebase onto `main` once 379
has merged.

## Global constraints

- Rust is the only boundary. The tarball, its file names, its `package.json` and everything the converter sends back
  are hostile.
- No cap on the size or number of entries of a download or unpack (owner decision 40). The limits are free storage
  keeping `RESERVE_BYTES`, time without progress (60 s), and the converter process's memory.
- The converter's memory limit guards only builds whose input size is not bounded: a build whose whole input is
  under a size cap (PiDroid's own source without packages) is neither limited nor refused. The unpacker's process has
  a fixed limit, and the header data before an entry is at most 1 MiB (spec, amendment).
- Nothing is half stored: the store only gains whole, checked packages.
- A package is stored only under the sha512 of its compressed file, from `https://registry.npmjs.org`, at the
  canonical address. No install scripts run. Nothing here parses JSON from a tarball in the core.
- The unit names no extension (owner decision 35).
- Comments describe the code as it is; no plan or task numbers in code.
- Cloud sessions: see `docs/agent-memory/cloud-toolchain.md` (Android SDK, Maven mirror) and
  `docs/agent-memory/runcloud-emulators.md`.

## New surface

For the PR description, and to list in the project chat (information, no answer awaited):

- **Stored format:** `<data>/packages/downloaded/<sha512 hex>/{pkg.tgz, meta.json, files/…}` and
  `<data>/packages/staging/` (emptied at start). Not exported or backed up yet (pid-1l8y adds backups). `meta.json`
  is `{"format":1,"name","version","bytes"}`; an unreadable one means the package is absent.
- **Converter op:** `Op::Unpack` and its record stream; `Converter::open` (any op, streamed in and out).
- **Core to platform (not for extensions):** `HostBridge.convertStream` / `convertStreamClose`; AIDL
  `IConvert.stream`.
- **Network:** `GET /net/https/org.npmjs.registry/…/-/….tgz` under a user job; audit `ext: "packages"`;
  `PrivateFetch::open_for_job`.
- **Core module:** `jsbuild::packages` (`LockEntry`, `PackageStore`, `add`).
- No `pidroid:*` export, manifest key, host function, grant kind or verb.

Architecture commitments that apply: Rust is the boundary (OD-13); core stays lean, this is a primitive with a narrow
interface (OD-35); limits come from the environment (OD-40); offline (OD-34): a stored package is never downloaded
again. Nearest existing mechanisms and why they are not reused: `pi_package.rs` / `skills.rs` hold archives in memory
under fixed caps; `Tree::from_tar` skips links and reads no gzip (spike point 4); `resources::install_archive` unpacks
trusted archives inside the core.

## Upstream check (2026-12-29)

- `tar` and `flate2` (already pinned) stream entries; `Entry::unpack_in` is not used, since it accepts links and the
  converter has no files.
- `deno_npm_cache` 0.81.0 copies with hard links, which Android refuses (design section 9). Not used.
- `ssri` (npm's integrity format) would pull a second `sha2`/`base64` line for what is one prefix and one base64
  decode: npm's registry gives one `sha512-` value. Not used.
- `semver` (dtolnay, already in `Cargo.lock`) checks exact versions.
- The registry answers a one-byte `Range` request with `Content-Range` (tested: `yaml` 2.9.1, 112114 bytes), and the
  short document carries `dist.unpackedSize`. Both are for the card (pid-1l8y, pid-vdfw), not this ticket.

## pid-7zx0: what is here and what waits

pid-7zx0 asks for skills, packages and extension snapshots to be staged on disk.

- **Here:** npm packages stream to disk from the start, and the reusable pieces live outside the packages unit:
  `disk_space::RESERVE_BYTES`, `DiskSpace::free`, and `staged::TreeWriter` (checked streaming writes into a staging
  folder).
- **Later, in pid-7zx0:** skill import (`skills.rs`), Pi package import (`pi_package.rs`), extension snapshots and
  `ext-staging` (`ext/snapshot.rs`), own-code overlay caps (`jsbuild/overlay.rs`). Their caps stand because reviews
  show content whole, so they wait for paged reviews on the shared review.

## Not in this ticket

The bundle, the lock file beside a version, the cards, the size look-up before Allow, backups, deleting unused
packages (pid-1l8y, pid-g9js). The resolver (pid-vdfw). Filling the shipped layer: no shipped package exists until
built-ins become installed extensions (pid-0q79, 2.7.0); the store only takes a read-only root for it.

## File structure

| File | Responsibility |
|---|---|
| `core/pidroid-core/src/jsbuild/packages/mod.rs` | `add`: fetch what is missing; `PackageError` |
| `…/packages/lock.rs` | `LockEntry`, `CheckedEntry`, name, version, address, integrity |
| `…/packages/fetch.rs` | download one tarball into staging as a user job |
| `…/packages/store.rs` | layout, staging, commit, `get`, `list` |
| `core/pidroid-core/src/staged.rs` | `TreeWriter` |
| `core/pidroid-core/src/disk_space.rs` | `free`, `RESERVE_BYTES` |
| `core/convert-wire/src/lib.rs` | `Op::Unpack`, unpack records |
| `core/convert/src/unpack.rs` | the streaming unpacker |
| `core/pidroid-core/src/convert.rs`, `jni/bridge.rs`, `ui/android/.../convert/*` | streamed conversion |
| `core/test-support/src/registry.rs`, `core/pidroid-core/tests/packages.rs` | mock registry, end-to-end tests |

---

### Task 1: Lock entry checks

**Files:** create `core/pidroid-core/src/jsbuild/packages/{mod.rs,lock.rs}`; modify `jsbuild/mod.rs`,
`core/Cargo.toml` (`semver = "=1.0.28"`), `core/pidroid-core/Cargo.toml`.

**Produces:**

```rust
pub const REGISTRY: &str = "https://registry.npmjs.org";
/// As a lock holds it: untrusted.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct LockEntry { pub name: String, pub version: String, pub resolved: String, pub integrity: String }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Integrity([u8; 64]);       // parse("sha512-<base64>"), hex() -> String (128 chars), of(digest)
#[derive(Debug, Clone)]
pub struct CheckedEntry { pub name: String, pub version: String, pub url: url::Url, pub integrity: Integrity }
pub fn name_ok(name: &str) -> bool;
pub fn tarball_url(name: &str, version: &str) -> String;
impl LockEntry { pub fn check(&self) -> Result<CheckedEntry, LockError>; }  // LockError: Display names the package
```

- [ ] **Step 1: failing tests** in `lock.rs`: accepted: `yaml 2.9.1`, `@scope/pkg 1.0.0-beta.1`
  (`https://registry.npmjs.org/@scope/pkg/-/pkg-1.0.0-beta.1.tgz`). Refused, one case each: name `../x`, `a/b`,
  `.a`, `_a`, `@s/`, 215 characters; version `^1.0.0`, `1.0`, `1.0.0/..`; address with another host, `http:`,
  userinfo, a host suffix (`registry.npmjs.org.evil.test`), a port, another package's file, `..`, a query;
  integrity `sha1-…`, a short sha512, bad base64, empty.
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --lib packages::lock` fails to compile.
- [ ] **Step 3:** implement:

```rust
pub fn name_ok(name: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty() && !p.starts_with(['.', '_'])
            && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    };
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(rest) => rest.split_once('/').is_some_and(|(s, n)| part(s) && part(n)),
            None => part(name),
        }
}

pub fn tarball_url(name: &str, version: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    format!("{REGISTRY}/{name}/-/{base}-{version}.tgz")
}
```

`check`: `name_ok`; `semver::Version::parse(version)` and `build.is_empty()`; `resolved == tarball_url(..)` (string
equality, so no URL normalisation can widen it); `integrity` is `sha512-` followed by base64 of exactly 64 bytes.

- [ ] **Step 4:** tests pass. **Step 5:** commit `Packages: check lock entries`.

### Task 2: Checked download into a staging file

**Files:** create `packages/fetch.rs`, `core/test-support/src/registry.rs`; modify `disk_space.rs`, `egress/mod.rs`,
`test-support/src/lib.rs`.

**Consumes:** `CheckedEntry`. **Produces:**

```rust
// disk_space.rs
pub const RESERVE_BYTES: u64 = 128 << 20;   // left free for the database, backups and the app's own writes
impl DiskSpace { pub fn free(&self, path: &Path) -> io::Result<u64>; }
// egress/mod.rs
impl PrivateFetch {
    /// One GET under user job lease `lease`, redirects not followed. Audited as `ext: "packages"`.
    pub async fn open_for_job(&self, lease: &str, url: &str) -> Result<FetchHead, EgressError>;
}
// packages/fetch.rs
pub const STALL: Duration = Duration::from_secs(60);
pub(super) async fn download(fetch: &PrivateFetch, job: &UserJob, entry: &CheckedEntry,
    to: &Path, disk: &DiskSpace) -> Result<(), Reason>;
pub enum Reason { Blocked, NotFound, Status(u16), Offline(String), Stalled, WrongBytes, Refused(String),
    StorageFull, Stopped, Io(String) }
```

`download`: open; 404 is `NotFound`, any other non-200 is `Status`; if `content-length` is present and
`free < length + RESERVE_BYTES`, `StorageFull` before a byte is written; each `fetch.read` under
`tokio::time::timeout(STALL, …)`; write and hash (`sha2::Sha512`) each chunk; check `free >= RESERVE_BYTES` every
4 MiB; `ENOSPC` is `StorageFull`; at the end compare with `entry.integrity`, else `WrongBytes`. The caller removes the
staging folder, so `download` never cleans up.

`open_for_job` builds the same `OpenArgs` as `open_with` with `redirect: Some("manual")`, `unchecked_3xx: true`, and
runs `inner.fetch` with `Who { call: Some(lease), ext: Some("packages") }`.

The job: `JobScope::new(&[("GET", url)…], "/workspace/.package-job", false)` over every entry's address. The folder is
required by `JobScope` and nothing writes to it. `job.rs` does not change.

`registry.rs` (in the style of `test-support/src/mcp.rs`): `MockRegistry::start(files: Vec<(String /*path*/,
Served)>)`, `enum Served { Ok(Vec<u8>), Status(u16), Redirect(String), Stall { send: usize, body: Vec<u8> } }`,
`origin()`, `requests() -> Vec<String>`.

- [ ] **Step 1: failing tests** in `fetch.rs` (`#[cfg(all(test, feature = "test-hooks"))]`, building an `Egress` as
  `egress/mod.rs`'s `a_user_job_reaches_only_its_scope` does, with
  `origin_rewrites: vec![("https://registry.npmjs.org".into(), mock.origin())]`): right bytes land in the file;
  one flipped bit is `WrongBytes`; 404; 500; a redirect is `Status(302)` and the target is never requested; a stall is
  `Stalled` (pause Tokio time); `DiskSpace::new(|_| Ok(0))` is `StorageFull` with an empty file; a saved deny of the
  registry is `Blocked`; an address outside the job's scope is refused.
- [ ] **Step 2:** run `cargo nextest run -p pidroid-core --features test-hooks --lib packages::fetch`; fails.
- [ ] **Step 3:** implement as above. **Step 4:** passes; `cargo nextest run -p pidroid-core --features test-hooks
  egress` still passes. **Step 5:** commit `Packages: download a tarball as a user job and check its hash`.

### Task 3: A real download on an emulator (early check)

The spike never downloaded anything. This proves DNS, TLS (`webpki-roots`), HTTP/2, the CDN's answer and the job's
scope on Android before more is built.

**Files:** modify `core/pidroid-core/src/jni/debug.rs` (op `packageFetch`),
`ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt` (suite `packages`, not part of `all`: it needs the
network), `scripts/emulator-selftest.sh` (list it under "on their own").

- [ ] **Step 1:** op `packageFetch {name, version, integrity}`: checks a `LockEntry` with `tarball_url`, takes the
  running agent's `private_fetch` and broker, downloads into the cache directory with `download`, returns
  `{bytes, ms}` or `{error}`, deletes the file. The debug build's origin rewrites do not list `registry.npmjs.org`,
  so it reaches the real one.
- [ ] **Step 2:** self-test `packages_real_download`: `yaml` `2.9.1`,
  `sha512-3NxN8+78OdzbT7C/WjGsyfPAtJaN3FNDsWxv7Y7mcDsT/oOmgW8BpyQQFFBnvZE3j9Y2Sdz1ULFLezL7Eb2yFw==`, expects
  112114 bytes; `packages_real_wrong_hash`: the same with one character changed, expects the wrong-bytes error.
- [ ] **Step 3:** `scripts/emulator-selftest.sh packages`; expect `SELFTEST DONE passed=2 failed=0`. Confirm no
  emulator is left running. If it fails, stop and report: it changes the plan.
- [ ] **Step 4:** commit `Packages: self-test a real download on a device`.

### Task 4: Streamed conversion, desktop

The converter's one call takes and returns whole byte arrays. A package set in memory would exhaust the app's process
long before the converter's, so both ops added or grown here stream.

**Files:** modify `core/pidroid-core/src/convert.rs`, `core/convert/src/lib.rs`, `core/Cargo.toml` (rustix feature
`event`).

**Produces:**

```rust
pub trait Converter {
    /// `op` with `input` piped in; the returned reader is the converter's output as it is produced.
    /// A read that gets nothing for `stall` fails with `io::ErrorKind::TimedOut`. Dropping it kills
    /// the converter.
    fn open(&self, op: Op, input: Box<dyn Read + Send>, stall: Duration)
        -> Result<Box<dyn Read + Send>, ConvertError> { Err(ConvertError::Failed("no converter".into())) }
}
/// Reads from a pipe, waiting at most `stall` for each piece.
pub(crate) struct StallReader<R: Read + AsFd> { inner: R, stall: Duration }
```

- [ ] **Step 1: failing tests** (`core/pidroid-core/tests/bundle_op.rs` has the fixtures): a bundle through `open`
  gives the same bytes as `run`; a converter that writes nothing for the stall time gives `TimedOut` (a test script as
  the child executable that sleeps); dropping the reader leaves no child process.
- [ ] **Step 2:** run; fails.
- [ ] **Step 3:** `StallReader::read` polls with `rustix::event::poll(PollFlags::IN, stall)` then reads.
  `ChildRunner::open`: spawn with the same `RLIMIT_AS` as `run` (no CPU or wall limit), copy `input` into stdin on a
  thread, return a struct owning the child (kill and wait on drop). `child_main` keeps reading `Op::Bundle`'s input
  whole (a bundler holds it anyway) but refuses nothing for its size when the op was started with
  `max_out == usize::MAX`, which is how the streamed bundle asks.
- [ ] **Step 4:** passes. **Step 5:** commit `Converter: stream input and output`.

### Task 5: Streamed conversion, Android

Same shape as codemode's `codemodeSpawn` / `codemodeKill`: a fresh isolated instance per call, raw descriptors to Rust,
unbinding kills it. It does not take `ConvertClient`'s one-at-a-time lock.

**Files:** modify `IConvert.aidl`, `ConvertService.kt`, `ConvertClient.kt`, `ConvertNative.kt`,
`core/convert/src/{android.rs,lib.rs}`, `HostBridge.kt`, `core/pidroid-core/src/jni/bridge.rs`.

**Produces:** AIDL `ParcelFileDescriptor stream(int op, in long[] params, in ParcelFileDescriptor input);`;
`ConvertNative.stream(op, params, inFd: Int, outFd: Int)` (Rust owns both descriptors);
`HostBridge.convertStream(op, params, inputFd): IntArray` = `[handle, readFd]` and `convertStreamClose(handle)`;
`AndroidBridge::open` implementing `Converter::open` with `std::io::pipe` for the input and `StallReader` for the
output.

- [ ] **Step 1:** service: `detachFd` both ends on the binder thread, run `ConvertNative.stream` on an 8 MiB-stack
  thread, return the read end. No watchdog and no size check: the client unbinds on a stall, and unbinding kills the
  process. Client: its own instance name per call, bound `BIND_AUTO_CREATE or BIND_NOT_PERCEPTIBLE`, in a map by
  handle. `crate::run_stream(op, input, output)` in the converter: `Op::Bundle` reads all, builds, writes.
- [ ] **Step 2:** self-test `convert_stream_bundle` in suite `packages`: the streamed bundle of a small tree equals the
  `run` bundle; `convert_stream_kill`: closing the handle mid-run ends the process.
- [ ] **Step 3:** `scripts/emulator-selftest.sh packages` and `scripts/pr-checks.sh kotlin-tests`; pass.
- [ ] **Step 4:** commit `Converter: stream through the isolated service`.

### Task 6: Measure bundling on a device (amendment points 3 to 5)

Measurement and a written result, no limits changed: pid-1l8y sets them from it.

**Files:** modify `jni/debug.rs` (op `packageBundleProbe {megabytes, files}`), `SelfTest.kt` (suite `packagesperf`);
create `docs/superpowers/spikes/2026-12-29-bundle-memory.md`.

- [ ] **Step 1:** the probe writes a tar to a cache file (not to memory): the installed base tree
  (`load_tree_verified`) plus `files` generated modules under `node_modules/probe-<i>/index.js` totalling
  `megabytes`, each exporting distinct functions, imported and called from the agent entry so nothing is tree-shaken.
  It streams it through `Op::Bundle { max_out: usize::MAX }` with a 10 minute stall and returns
  `{ok, ms, out_bytes, outputs, error}`, discarding the output as it reads.
- [ ] **Step 2:** run 16, 32, 64, 128, 256 and 512 MiB (files of 100 KiB), then 64 MiB as 5,000 small files. After
  each, send a turn to the mock model and check the app and runtime processes have the same pids. Record converter
  `VmHWM`, time, the device's RAM (`/proc/meminfo`), and what a killed converter looks like (`Crashed`).
- [ ] **Step 3:** record: the largest set that bundles; whether any size took down more than the converter (if so, the
  input stand-in the amendment describes, derived from these numbers); the time at the largest size (for the
  deadline); and `outputs`, the number of output files, against `MAX_COMPILE_MODULES` (256). That constant counts
  **output chunks** of one compile exchange (the base has about 40), not the modules bundled in, and an extension
  bundles to one file (`code_splitting: false`). Keep it unless the architect says otherwise.
- [ ] **Step 4:** also check a 1 MiB `.js` file in `node_modules` bundles: a package file takes the Rolldown path and
  never the transpile op, so its 512 KiB per-file cap does not apply.
- [ ] **Step 5:** add the findings as a note on pid-1l8y; commit `Packages: measure bundling on a device`; push.
  Report the numbers to the architect before Task 7 if anything but the converter died.

### Task 7: The streaming unpacker

**Files:** create `core/convert/src/unpack.rs`; modify `core/convert-wire/src/lib.rs`, `core/convert/src/lib.rs`,
`core/convert/Cargo.toml` (`tar`, `flate2`, `serde_json` as dependencies), `core/pidroid-core/src/convert.rs`
(`Op::Unpack` gets `CHILD_MEMORY_BYTES`), `ConvertNative.kt` (op 5).

**Produces:** `Op::Unpack` (code 5, no params, stream only; its process limits its memory) and

```rust
// convert-wire: tag u8, strings as u32 length + bytes, then COMPLETE after Done or Refused.
pub enum UnpackRecord { File { path: String, size: u64 } /* `size` bytes follow */,
                        Done { name: String, version: String }, Refused(String) }
pub fn write_record(w: &mut impl Write, r: &UnpackRecord) -> io::Result<()>;
/// A path or message is at most 4096 bytes, a name or version 256; more is `InvalidData`.
pub fn read_record(r: &mut impl Read) -> io::Result<UnpackRecord>;
// convert
pub fn unpack(tgz: impl Read, out: &mut impl Write) -> io::Result<()>;
```

Rules (refuse, never skip; adapted from the spike's `unpack_tgz`, but writing each file as it is read):

- entry types other than file and directory (symlink, hardlink, FIFO, devices, sparse) refused; `XGlobalHeader`
  ignored;
- path: UTF-8, relative, no `\`, NUL, empty, `.` or `..` segment; one top folder, which is stripped; a second one and
  a file at the top refused;
- duplicates, and a path that is both file and folder, refused (both orders);
- a `node_modules` segment refused ("carries its own node_modules"); a `*.node` file or a top-level `binding.gyp`
  refused ("has a native add-on");
- no `package.json`, or one without string `name` and `version`, refused;
- no count or size cap. A short read (truncated file) returns an error.

`package.json` alone is also kept in memory, for `Done`. Directory entries write nothing.

- [ ] **Step 1: failing tests** in `unpack.rs`, tarballs built in code (for bad paths set
  `header.as_old_mut().name` directly, since `tar::Builder` refuses `..`): one per rule above, plus truncated gzip,
  not gzip, a header claiming 8 GiB with no data, a long (over 100 bytes) valid path, 20,000 empty files accepted,
  and a good package whose records read back file for file.
- [ ] **Step 2:** fails. **Step 3:** implement; `run_stream` and `child_main` call `unpack(stdin, stdout)` with no
  buffering of either. **Step 4:** `cargo nextest run -p pidroid-convert -p pidroid-convert-wire` passes.
- [ ] **Step 5:** commit `Converter: unpack an npm tarball as a stream`.

### Task 8: The writer and the store

**Files:** create `core/pidroid-core/src/staged.rs`, `packages/store.rs`; modify `lib.rs`, `datadir.rs`
(`packages_dir()`, the layout comment and the formats table).

**Produces:**

```rust
// staged.rs
pub(crate) struct TreeWriter { root: PathBuf, disk: DiskSpace }
impl TreeWriter {
    /// Writes `size` bytes of `from` at relative `path`. Refuses a path that leaves `root`, an
    /// existing file, and a write that would leave less than `RESERVE_BYTES` free.
    pub(crate) fn file(&mut self, path: &str, size: u64, from: &mut impl Read) -> Result<u64, WriteError>;
}
pub(crate) enum WriteError { BadPath(String), Exists(String), StorageFull, Short, Io(io::Error) }
// packages/store.rs
pub struct PackageStore { /* <data>/packages, an optional read-only shipped root, DiskSpace */ }
pub struct StoredPackage { pub name: String, pub version: String, pub files: PathBuf, pub bytes: u64 }
impl PackageStore {
    pub fn open(packages_dir: PathBuf, shipped: Option<PathBuf>, disk: DiskSpace) -> io::Result<Self>;
    pub fn get(&self, integrity: &Integrity) -> Option<StoredPackage>;   // shipped, then downloaded
    pub fn list(&self) -> io::Result<Vec<StoredPackage>>;
    pub(super) fn staging(&self) -> io::Result<Staging>;                 // random folder, removed on drop
    pub(super) fn commit(&self, staging: Staging, integrity: &Integrity, meta: Meta) -> io::Result<()>;
}
```

`TreeWriter` holds no set of names: it checks each segment, `create_dir_all`s the parent and opens with `create_new`,
so the file system finds duplicates and clashes; it never creates a link. It checks free space before the file, after
every 1 MiB, and every 64 files (empty files use space too). `open` removes `staging/`. `commit` writes `meta.json`,
syncs the tree (as `resources::install_archive` does), renames to `downloaded/<hex>` and syncs the parent; if the
target already holds a valid package, the staging folder is dropped and that is success.

- [ ] **Step 1: failing tests:** `TreeWriter`: `a/../b`, `/a`, empty, duplicate, file then folder, folder then file,
  `DiskSpace::new(|_| Ok(RESERVE_BYTES))` refuses, a short source, an 8 GiB claim against a small fake free space.
  Store: commit then `get`; reopen still finds it; staging left by a "crash" is gone after `open`; an unreadable
  `meta.json` is absent; the shipped root is found first and is never written; two commits of one hash.
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes. **Step 5:** commit `Packages: the store`.

### Task 9: `add`, and the hostile and wrong cases end to end

**Files:** modify `packages/mod.rs`; create `core/pidroid-core/tests/packages.rs` (register it in
`tests/integration.rs` under `#[cfg(feature = "test-hooks")]`).

**Produces** (what pid-1l8y calls):

```rust
pub struct FetchEnv { pub broker: Arc<Broker>, pub fetch: PrivateFetch, pub converter: Arc<dyn Converter> }
pub struct Progress { pub package: String, pub done: usize, pub total: usize }
/// Stores every entry not already stored, downloading under one user job over exactly their
/// addresses. Stops at the first failure; packages already committed stay.
pub async fn add(store: &Arc<PackageStore>, env: &FetchEnv, entries: &[CheckedEntry],
    progress: &(dyn Fn(Progress) + Send + Sync)) -> Result<(), PackageError>;
pub struct PackageError { pub package: String /* name@version */, pub reason: Reason }
```

For each missing entry: staging; `download` to `pkg.tgz`; on a blocking thread, `converter.open(Op::Unpack, file,
STALL)`, then loop on `read_record`, sending each `File` to a `TreeWriter` on `files/`; `Done` must name the entry's
name and version (else `Refused("holds another package")`) and be followed by `COMPLETE`; then `commit`. An end of
stream before `Done` is `Refused("could not be unpacked")`; a `TimedOut` read is `Stalled`. Dropping the future sets a
flag the blocking loop checks between records (`Stopped`). `Display` of `PackageError` is one plain sentence naming the
package and the reason, e.g. "Could not add yaml@2.9.1: the download did not match what was expected."

- [ ] **Step 1: failing tests** with `MockRegistry`, real `ChildRunner`
  (`env!("CARGO_BIN_EXE_pidroid-convert")`): two packages (one scoped) stored with right files; a second `add` makes
  no request; then each of: wrong bytes, 404, offline (mock stopped), symlink tarball, `..` tarball, bundled
  `node_modules`, another package under this name, truncated gzip with a matching hash, storage full during unpack.
  After every failure: `get` is `None`, `staging/` is empty, and `downloaded/` holds only the packages that
  succeeded. A gzip bomb (1 GiB of zeros in one entry) against a fake 64 MiB of free space is `StorageFull`.
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:**
  `cargo nextest run -p pidroid-core --features test-hooks packages` passes. **Step 5:** commit
  `Packages: add a lock's packages to the store`.

### Task 10: End to end on an emulator, and wrap up

- [ ] **Step 1:** change the `packageFetch` debug op to call `add` with a store in the cache directory, and extend
  `packages_real_download` to check `meta.json` and `files/package.json`; add `packages_real_set` with `yaml` 2.9.1
  and `isomorphic-git` (take its integrity from `runtime-js/package-lock.json`, its dependencies are not needed).
  Run `scripts/emulator-selftest.sh packages`; record bytes and times in the PR.
- [ ] **Step 2:** `cargo tree -p pidroid-core -e normal | grep -c rolldown` is 0 and `scripts/pr-checks.sh` passes.
- [ ] **Step 3:** fresh reviewer (no build context) checks the diff against the spec, the amendment and
  `docs/architecture.md`. PR with a "New surface" heading (above); tickets: close pid-u2z3 with the merge, note on
  pid-7zx0 what is done here, note on pid-1l8y: backups of `pkg.tgz`, the size look-up (`Content-Range`,
  `dist.unpackedSize`), memory message, deleting unused packages.

## Decisions this plan makes

1. **Reserve: 128 MiB**, in `disk_space.rs`, for any streaming writer. No measurement behind it: it is a margin over
   the database, its pre-upgrade backup and `LOW_BYTES` (8 MiB). Share it with pid-ruzu if that needs one.
2. **Stall: 60 s** for a download read and for converter output.
3. **A stored package keeps `pkg.tgz`** for backups (design 5.6): it costs about a third more space.
4. **Native add-on** means a `*.node` file or a top-level `binding.gyp`.
5. **The shipped layer** is a second read-only root with the same layout; nothing fills it yet.
6. **A failed `add` keeps what it already committed:** they are whole and checked, and a retry skips them.

## Open questions

- The amendment says to measure "on a phone"; Task 6 measures on a run.cloud emulator. Is that enough, or should the
  owner run `packagesperf` on their phone before pid-1l8y removes the caps?
- Amendment point 4 (remove the 256 cap): see Task 6 step 3. Ask the architect.
