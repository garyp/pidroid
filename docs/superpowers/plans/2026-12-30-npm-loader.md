# Extensions built from a lock (pid-1l8y) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development or
> superpowers:executing-plans. Tests first, one commit per task, steps use checkboxes.

**Goal:** An extension with npm dependencies and a lock installs from one reviewed card, runs, turns back on and
restores with no network.

**Architecture:** The package unit (`jsbuild/packages`) learns to read a lock, fill the store and have the converter
bundle a set of files with it; it knows no extension. `ext` keeps one built bundle beside each installed version and
loads that instead of transpiled files. Install downloads, builds and tests outside the agent slot, under the
foreground service, and only then places the version.

**Tech Stack:** Rust, Rolldown 1.5.1 (converter), `deno_semver`, `path-browserify`, Flutter (review card),
flutter_rust_bridge.

**Spec:** `docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md` sections 4.2, 5.1, 5.2, 5.6 and the
last section, **Amendment, 2026-12-29 (limits)**, which wins. Spikes:
`docs/superpowers/spikes/2026-12-28-npm-packages.md`, `docs/superpowers/spikes/2026-12-29-bundle-memory.md`. The
spike's code (project files, `spikes/pid-98fe-spike-code.patch`, `SharedPackages` and `build_extension`) is a
reference: do not apply it.

Base: `main`, which holds the package store (PR 435) and one record of what waits for the user (PR 437).

The architect's review of 2026-12-30 (yes with changes) is applied here, and the design's amendment of the same date
lists where this plan differs from the design.

## Global constraints

- Rust is the only boundary. The lock, every package file and everything the converter returns are hostile.
- A package change is one more part of the extension review: no new review kind, tool, host function or verb.
- A shared package (a package with a spec in the import map's `specs`) is never downloaded or bundled. A version
  mismatch warns; it never refuses.
- Nothing is half installed: the version row is written last, after download, build and tests.
- Nothing is resolved between the card and the install: Install uses exactly the staged lock.
- Install scripts never run. From `https://registry.npmjs.org` only (`LockEntry::check`).
- No cap on the number or size of packages. Limits are free storage keeping `RESERVE_BYTES`, the converter's memory
  (a build with packages always states `set_bytes > 0`, so it is limited) and the runtime's frame size for one built
  file.
- A version installed with unused `dependencies` keeps loading exactly as before.
- The column goes into `SINCE_2_5_0`, the one batch from 2.5.0, so 2.5.0 data migrates, and `policy.db` takes schema
  version 22, so that a development database without the column is refused. 21 is pid-c5au's (move of own-code
  proposals to the shared review); whichever of the two merges second keeps the higher number and both changes.
- `jsbuild/packages` names no extension (owner decision 35). Comments describe the code; no plan or task numbers.
- Offline (owner decision 34): with the packages stored, propose, install, load, turn on and restore use no network.
- Cloud sessions: `docs/agent-memory/cloud-toolchain.md`, `cloud-disk.md`, `feature-gated-tests.md`,
  `commits-and-generated-code.md`, `rustfmt-hidden-modules.md`.

## Review Focus

1. A lock exactly as `npm install` writes it (shared peers and their subtree listed with `"peer": true`, `dev`
   entries, two versions of one package nested, an `npm:` alias): accepted; only what the extension needs is
   fetched. Task 2.
2. A package that `require()`s a missing optional package inside `try`: builds; the require throws at run time.
   Task 4.
3. Stop, app close or restore during a download or build: nothing installed, no staging left, the card can be tried
   again. Task 11.
4. An app update or a restore leaves an installed version without a usable build: it is rebuilt offline and loads;
   it is never loaded half. Task 8.
5. A set too large for the free memory, or one built file too large to load: the card gives the numbers. Tasks 7, 11.

## Decisions this plan makes

| # | Question | Decision |
|---|---|---|
| D1 | What is the lock? | npm's `package-lock.json`, `lockfileVersion` 3, a file of the extension. It is what a repository ships, its `node_modules/…` keys are the layout, and it is pinned, installed, edited and backed up with the version's files. pid-vdfw writes it into the staged snapshot. |
| D2 | Which versions are bundled? | A version whose `package.json` needs a package that is not shared, **and** was installed by this flow: column `extensions.bundled`. So an old version that merely holds a lock keeps loading as before. |
| D3 | Where is the build? | `<data>/ext-builds/<name>/<version>/`, derived, not backed up, rebuilt from the store when missing or out of date. |
| D4 | How does the converter know it builds an extension? | A file `pidroid-build.json` at the root of the input tar. `Op::Bundle`, the wire and Kotlin are unchanged. Extension files sit under `ext/`, so an extension cannot supply that file. |
| D5 | When are tests run? | At propose time when every package is already stored; else after Allow, before anything is placed, and the card says so. |
| D6 | Which Node modules? | The extension's own code may import `node:path`. A package may import any module `build-config.json` `shims` has a shim for, `pako` excepted (its shim is PiDroid's size cap). No patches apply. Anything else fails the build, naming the package and module. |
| D7 | The size and publish date of a package not yet stored | They need the registry, so they come with the look-up request of pid-vdfw. Here the card gives exact sizes for stored packages and says the download size is not known yet for the rest. |
| D8 | Lock consistency | `packages[""]`'s `dependencies`, `peerDependencies` and `optionalDependencies` equal `package.json`'s, as maps of strings. |
| D9 | npm ranges on shared packages | `deno_semver` (the family of the owner's `deno_npm`). |
| D10 | Deleting unused packages, space in Settings, the store list tool | pid-g9js. |
| D11 | Which converter entry point? | `Converter::bundle_to_file`. It shares `bundle_of`'s memory limit and turn (`limited`), and unlike `bundle_of` holds neither input nor output and has no 64 and 32 MiB caps. `bundle` and `bundle_of` stay for builds under those caps. |

## New surface

For the PR description and the project chat; the architect answers yes or no before the merge.

- **Manifest:** `dependencies`, `peerDependencies`, `optionalDependencies` take effect; `package-lock.json` (v3) is
  read as the extension's lock.
- **Extension imports:** `node:path`. **Deprecated:** `resolvePath` from `pidroid:files`, an alias in 2.6.0.
- **Stored formats:** `extensions.bundled`; `<data>/ext-builds/<name>/<version>/{build.json, *.mjs}`
  (`build.json` `format` 1); `<data>/packages/incoming/<sha512 hex>.tgz`; backup members
  `packages/<sha512 hex>.tgz`; `packages` in the stored `ProposalCard` JSON.
- **Converter:** `pidroid-build.json` in a bundle's input tar; the extension build in `pidroid-bundle`.
- **Trusted screens:** the Packages section, folded lines, progress and **Stop** on an applying review, one line when
  an older version with packages is turned on.
- **UI API:** `stop_review(id)`, a call of its own.
- **Build memory record:** `<data>/build-memory.json` (`format` 1, the last 20 memory-limited builds, not exported);
  `packageBuilds` in Diagnostics (`UiDebugInfo.package_builds`) and in the bug report's manifest; the converter's
  bundle output states its peak memory.
- **Core:** `AwakeHolds` (core work keeps the foreground service); dependency `deno_semver`.
- No host function, grant kind, verb or `pidroid:*` export is added.

Commitments that apply: OD-13, OD-34, OD-35, OD-36, OD-37, OD-39 (`node:path`), OD-40. Nearest existing mechanisms:
`ext::prepare` with `TranspileCache` loads files one by one and cannot resolve packages; `build_agent` builds
PiDroid's tree with built-in-only plugins and PiDroid's patches; `Converter::bundle` holds input and output whole
under caps.

## File structure

| File (under `core/pidroid-core/src` unless said) | Responsibility |
|---|---|
| `jsbuild/packages/npm_lock.rs` | parse and check `package-lock.json` |
| `jsbuild/packages/summary.rs` | what the card says about a lock, against the previous one |
| `jsbuild/packages/build.rs` | input tar from the store and base, run the build into a folder |
| `core/bundle/src/extension.rs` | `build_extension` and its import plugin |
| `core/convert-wire/src/lib.rs` | `decode_bundle_to_dir` |
| `ext/bundle.rs` | one version's build: make, check, load, remove |
| `ext/install.rs` | the apply of a review with packages, progress and Stop |
| `awake.rs` | holds that keep the wake plan active |

---

### Task 1: The `bundled` column

**Files:** modify `policy/schema.rs`, `ext/store.rs`, `export/compose.rs`.

**Produces:** `ExtensionVersion.bundled: bool`; `ExtensionStore::place` takes `bundled: bool`.

- [x] **Step 1: failing tests** in `policy/schema.rs`: `release_2_5_0_data_gains_bundled_false` (open a 2.5.0
  database holding an `extensions` row; `SELECT bundled` is 0). In `ext/tests.rs`: `place(id, true)` gives a version
  with `bundled`; `install` (which places with `false`) does not.
- [x] **Step 2:** `cargo nextest run -p pidroid-core --features test-hooks schema ext::` fails.
- [x] **Step 3:** add `ALTER TABLE extensions ADD COLUMN bundled INTEGER NOT NULL DEFAULT 0;` to `SINCE_2_5_0` and
  set `VERSION` to 22; add `bundled` to `COLUMNS`, the row reader, `place`'s `INSERT` and compose's
  `take("extensions", …)` column list.
- [x] **Step 4:** tests pass, with `backup` and `export` tests. **Step 5:** commit `Extensions: record which versions
  are bundled`.

### Task 2: Read a lock

**Files:** create `jsbuild/packages/npm_lock.rs`; modify `jsbuild/packages/mod.rs`.

**Produces:**

```rust
/// What a package.json asks for; a value that is not a string is an error.
pub struct Declared {
    pub dependencies: BTreeMap<String, String>,
    pub peer_dependencies: BTreeMap<String, String>,
    pub optional_dependencies: BTreeMap<String, String>,
}
impl Declared {
    pub fn parse(package_json: &[u8]) -> Result<Self, NpmLockError>;
    /// Some dependency, peer or optional dependency is not a shared package.
    pub fn needs_packages(&self, shared: &BTreeSet<String>) -> bool;
}
pub struct LockedPackage {
    /// The lock's key, `node_modules/a/node_modules/b`.
    pub place: String,
    pub entry: CheckedEntry,
    pub dependencies: BTreeMap<String, String>,
    pub peer_dependencies: BTreeMap<String, String>,
}
/// Every package the consumer needs, by place.
pub struct Lock { pub packages: Vec<LockedPackage> }
impl Lock {
    pub fn parse(lock_json: &[u8], declared: &Declared, shared: &BTreeSet<String>) -> Result<Self, NpmLockError>;
    pub fn entries(&self) -> Vec<CheckedEntry>;   // once per integrity
}
/// The package a spec belongs to: `@s/n/sub` -> `@s/n`.
pub fn package_of(spec: &str) -> &str;
pub const LOCK_FILE: &str = "package-lock.json";
pub struct NpmLockError(pub String);   // Display: one plain sentence naming the package
```

Rules: `lockfileVersion` is 3; D8; walk from the declared names, resolving a name from a place as Node does
(`<place>/node_modules/<name>`, then each parent's, then `node_modules/<name>`), following each entry's
`dependencies`, `peerDependencies`, `optionalDependencies`; never enter a shared name; entries the walk does not
reach (`dev`, shared subtrees) are ignored. Each place segment passes `name_ok`. A reached entry: `name` if present
(alias) else the last name of its key; `LockEntry{..}.check()`. `link` or `inBundle` refused. A dependency value
starting `file:`, `link:`, `git`, `http`, `github:` or `workspace:` refused. A missing target of a required
dependency refused ("the lock is incomplete"); of an optional or peer one, skipped. A reached entry with `optional`
and `os` or `cpu` is skipped (a native build for one platform). Integrity or address missing: refused by `check`.

- [x] **Step 1: failing tests:** a real npm lock fixture (make it with `npm install --package-lock-only` for
  `yaml@2.9.1` plus a peer `@earendil-works/pi-schema`, a dev dependency and an alias; commit it under
  `core/pidroid-core/tests/fixtures/npm-lock/`); two versions nested; each refusal above; `needs_packages` false
  for only-shared and for none.
- [x] **Step 2:** `cargo nextest run -p pidroid-core --lib npm_lock` fails.
- [x] **Step 3:** implement. **Step 4:** passes. **Step 5:** commit `Packages: read an npm lock`.

### Task 3: What the card says about packages

**Files:** create `jsbuild/packages/summary.rs`; modify `core/Cargo.toml`
(`deno_semver = "=0.10.2"`), `core/pidroid-core/Cargo.toml`.

**Consumes:** `Declared`, `Lock`, `PackageStore::get`, `derived::current().versions` (`<package>@<version>`).
**Produces:**

```rust
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct PackagesSummary {
    /// The asked-for packages, `name version`, with `+`, `−` or `old → new` against the previous version.
    pub asked: Vec<String>,
    /// The other packages of the lock, the same form.
    pub others: Vec<String>,
    /// Bytes of stored packages' compressed files, and how many are not stored.
    pub stored_bytes: u64,
    pub to_download: usize,
    /// Lines the user must see: shared version mismatches.
    pub warnings: Vec<String>,
}
pub fn summarize(declared: &Declared, lock: &Lock, previous: Option<(&Declared, &Lock)>,
    store: &PackageStore, running: &BTreeMap<String, String>) -> PackagesSummary;
```

Warning text: `Made for <package> <range>, PiDroid has <version>.` (`<name> needs <package> <range>, …` when a
locked package declares it). Check the extension's own `dependencies` and `peerDependencies` and every locked
package's; a range `deno_semver` cannot parse counts as not matching. Every name and range is passed through
`crate::ext::proposal::clean` by the caller, not here.

- [x] **Step 1: failing tests:** added, removed, changed; a matching range warns nothing; `1.10.0` against `1.12.0`
  warns with that text; a locked package's mismatch names it; `to_download` with one of two stored.
- [x] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes. **Step 5:** commit `Packages: summarize a lock
  for review`.

### Task 4: The extension build in the converter

**Files:** create `core/bundle/src/extension.rs`, `core/bundle/tests/extension.rs`; modify `core/bundle/src/lib.rs`,
`build.rs` (make `run`, `reject_unresolved`, `exported_names` `pub(crate)`), `core/convert/src/bundle.rs`.

**Produces:**

```rust
pub const BUILD_REQUEST: &str = "pidroid-build.json";
#[derive(Serialize, Deserialize)]
pub struct BuildRequest {
    pub entries: Vec<String>,                       // paths under `ext/`
    pub test: Option<String>,                       // under `ext/`
    pub shared: BTreeMap<String, Vec<String>>,      // spec -> export names (import map specs and test specs)
}
pub fn build_extension(tree: &Tree, request: &BuildRequest) -> Result<BuildOutput, BuildError>;
```

Output: `entry` is `e0.mjs`; `chunks` holds `e1.mjs…`, `test.mjs` and `chunk-<hash>.mjs`, all flat. `bundle()` in
the converter calls `build_extension` when the tree has `BUILD_REQUEST`, else `build_agent`.

Options: ESM, `Platform::Neutral`, code splitting on, `main_fields ["module","main"]`, conditions
`["browser","import","default"]`, alias field `browser`, inject `build-config.json`'s `inject`, `UnusedPrelude` and
`SourcePatches` not used. One plugin, in this order for a specifier:
1. `pidroid:*`: external when the importer is under `ext/` but not `ext/node_modules/`; else refused. This is not a
   security rule: a package's code runs in the extension's realm with the extension's permissions. No package that
   imports `pidroid:*` exists yet, and allowing one later breaks nothing, so a helper library for extensions is not
   ruled out.
2. A spec in `shared`: a virtual module re-exporting the external spec (`export * from S;`, plus
   `export { default } from S;` when its names hold `default`). `path` means `node:path`.
3. Another subpath of a shared package: refused, listing the allowed ones.
4. A `shims` specifier other than `pako`, from a package: the shim's tree path.
5. Relative from `ext/`: must stay under `ext/`. Bare from `ext/`: resolved under `ext/node_modules` only; a
   resolution outside `ext/` is refused (only shims and injected files may reach the base tree).
6. From the extension's own code, a Node module other than `node:path`: refused.
7. Unresolved bare `require` inside `ext/node_modules/` that is not a Node module: a virtual module that throws
   `Cannot find package "x"`. Unresolved otherwise: refused, naming importer and specifier.

- [x] **Step 1: failing tests** (trees built in code): ESM and CommonJS dependencies bundle; ESM and CJS importers of
  a shared spec keep it external; `@earendil-works/pi-ai/other` refused; `pidroid:ui` from the extension kept, from a
  package refused; two entries and a test share one chunk; two versions of one package both present; `browser` field
  honoured; `import fs from "node:fs"` in a package builds (stub), `node:net` refused naming both; `fs` in the
  extension's own code refused; a `try { require("missing") } catch {}` package builds; an import of a base package
  not in the lock refused; TypeScript entry with `import type` of an unlisted package builds.
- [x] **Step 2:** `cargo nextest run -p pidroid-bundle --features build --test extension` fails.
- [x] **Step 3:** implement. **Step 4:** passes, and `-p pidroid-bundle -p pidroid-convert`. **Step 5:** commit
  `Bundle: build an extension with its packages`.

**As built.** The base's `node_modules` are moved to `src/node-shims/node_modules/` before the build, so nothing under
`ext/` can resolve into them; the injected files are the one import allowed from there. A package's own `browser` map
for a Node module wins over PiDroid's shim for it.

### Task 5: A build's output to a folder, and Stop

**Files:** modify `core/convert-wire/src/lib.rs`, `core/pidroid-core/src/convert.rs`, `jni/debug.rs`.

**Produces:**

```rust
// convert-wire: reads `encode_bundle`'s form from `wire`, writing each file as it comes; returns their names.
pub fn decode_bundle_to_dir(wire: &mut impl Read, dir: &Path, max_file: u64)
    -> Result<Result<Vec<String>, String>, DecodeError>;
pub enum DecodeError { Wire(WireError), TooLarge { name: String, bytes: u64 }, Io(io::Error) }
// convert.rs: bundle_to_file gains a stop flag, honoured by a `Watched` read.
fn bundle_to_file(&self, input, size, to, disk, stall, stop: Option<&AtomicBool>) -> Result<u64, BundleError>;
```

A name must be one path segment ending `.mjs`; a repeated name is `Invalid`; the output is complete only with the
final `COMPLETE`.

- [x] **Step 1: failing tests:** round trip of `encode_bundle`; `../x.mjs`, `a/b.mjs`, duplicate, cut-short and a
  file over `max_file` refused; a silent child converter ends within a second of the stop flag being set.
- [x] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes (`bundle_op` too). **Step 5:** commit
  `Converter: stop a streamed build and split its output`.

### Task 6: `node:path`, and `resolvePath` becomes a deprecated alias (pid-u9h8)

**Files:** modify `runtime-js/package.json` (`path-browserify` `1.0.1`), `src/node-shims/path.ts`,
`src/virtual-modules.ts`, `build-config.json` (`virtualSpecs` gains `node:path`; `pidroidModules.files` keeps
`resolvePath`), `src/pidroid/files.ts`, `src/pidroid/modules.d.ts`, `src/builtins/{git,tickets,device}/index.ts`,
`agent-docs/docs/extensions.md`; test `runtime-js/test/node-path.test.mjs`.

**Produces:** `node:path` (default and named: `resolve join normalize isAbsolute relative dirname basename extname
parse format sep delimiter posix`); `win32` keeps only `isAbsolute`. `resolve` with no absolute argument starts at
`/` (there is no process cwd).

`resolvePath` stays exported from `pidroid:files` in 2.6.0 as a one-line alias, `posix.resolve(cwd, path)`, marked
`@deprecated` in the types and the guide: an installed extension is the user's data, and an update must not stop it
loading. Removing it is pid-b9l1, which first has the app tell the user which installed extensions import it.

- [ ] **Step 1: failing test:** `path.posix.resolve(cwd, p) === toolPath(p, cwd)` over `""`, `.`, `..`, `a//b`,
  `a/`, `/abs/../x`, `../../../x`, names with spaces and `#?%`; `@a2ui/agent`'s two `isAbsolute` uses still pass.
  Where they differ (a trailing slash), stop and report.
- [ ] **Step 2:** `npm test` in `runtime-js` fails.
- [ ] **Step 3:** implement; the shim re-exports `path-browserify`. Built-ins call `path.posix.resolve(cwd, p)`.
  Docs: `node:path` in Available Imports; `resolvePath` is deprecated there, use `node:path`.
- [ ] **Step 4:** `npm test`, `npm run typecheck`, `npm run gen:types`, `npm run build`; the Rust tests that pin the
  import map or builtin lists (see `prefilled-base-cache.md`); `npm-deps-notices.md` for the notices.
- [ ] **Step 5:** commit `Extensions: node:path; resolvePath deprecated`. Release note line in the PR.

### Task 7: Build a consumer from the store

**Files:** create `jsbuild/packages/build.rs`, tests in `core/pidroid-core/tests/packages.rs`.

**Consumes:** `Lock`, `PackageStore::get`, `BaseTree::load_tree_verified`, `BuildRequest`,
`Converter::bundle_to_file`, `decode_bundle_to_dir`. **Produces:**

```rust
/// One built file may not exceed what a runtime frame carries to the engine.
pub const MAX_BUILT_FILE: u64 = (pidroid_runtime::wire::MAX_FRAME_BYTES - 4096) as u64;
pub const BUILD_STALL: Duration = Duration::from_secs(120);
pub struct Consumer<'a> { pub files: &'a BTreeMap<String, Vec<u8>>, pub request: BuildRequest, pub lock: &'a Lock }
/// Writes the built files into the empty folder `to` and returns their names. Blocking.
pub fn build(store: &PackageStore, base: &pidroid_bundle::Tree, converter: &dyn Converter,
    consumer: &Consumer<'_>, to: &Path, stop: &AtomicBool) -> Result<Vec<String>, PackagesBuildError>;
pub enum PackagesBuildError { Missing(String /* name@version */), Refused(String), Memory { needed: u64, free: u64 },
    TooLarge { bytes: u64 }, StorageFull, TimedOut, Stopped, Unavailable(String) }
```

The input tar is written to a file in the store's `staging/` (never held in memory): `pidroid-build.json`,
`build-config.json`, the base's `src/node-shims/**` and `node_modules/{buffer,base64-js,ieee754,path-browserify,
@noble/hashes}/**`, `ext/<files>`, and `ext/<place>/**` for each locked package, leaving out `*.d.ts`, `*.d.mts`,
`*.d.cts`, `*.map` and `*.md`. `set_bytes` is the bytes of the packages' files put in (at least 1). `Display`:
`Memory` is "These packages need about N MB of memory to build, and M MB is free."; `TooLarge` is "One built file is
N MB; PiDroid loads at most 16 MB."; `TimedOut` is "Building ran out of time."

`MAX_BUILT_FILE` is a named, temporary limit (the runtime's frame size, our own constant, not the phone's; under owner
decision 40 the engine's heap should be the only limit). It is listed in the limits audit, the card shows both numbers,
and pid-08ul makes the runtime take a built file in pieces and removes it. Splitting the output further is not an
option: code splitting is on and a module cannot be cut.

- [ ] **Step 1: failing tests** with `ChildRunner`, the installed base and packages added from `MockRegistry`: a
  build of an extension using a dependency; a build importing **every** shim from a package succeeds (else the base
  closure lacks a file: add it to what the agent build reads); a lock entry not stored is `Missing`; the excluded
  suffixes are absent from the tar; a converter with `free_memory` of 1 MB is `Memory` with both numbers; nothing
  stays in `staging/` after a failure.
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --features test-hooks packages` fails. **Step 3:** implement.
  **Step 4:** passes. **Step 5:** commit `Packages: build from the store`.

### Task 8: Keep and load a version's build

**Files:** create `ext/bundle.rs`; modify `ext/loader.rs`, `ext/store.rs`, `ext/tests.rs`, `agent.rs`
(`load_version`, `is_stale`, `retest`, the store's `PackageStore` in its settings), `app.rs` (open one
`PackageStore` per process and pass it in `AgentConfig.packages: Option<Arc<PackageStore>>`; `None` opens one),
`datadir.rs` (layout comment, formats table, `ext_builds_dir`).

**Produces:**

```rust
pub struct BuildMeta { pub format: u32 /*1*/, pub digest: String, pub api_stamp: String,
    pub entries: Vec<String>, pub test: Option<String>, pub files: BTreeMap<String, String /*sha256*/> }
pub struct ExtBuilds { /* <data>/ext-builds, with staging/ */ }
impl ExtBuilds {
    pub fn make(&self, deps: &BuildDeps, snap: &Snapshot, m: &Manifest, stop: &AtomicBool) -> Result<Staged, BuildFail>;
    pub fn keep(&self, staged: Staged, name: &str, version: &str) -> io::Result<()>;  // rename into place
    pub fn current(&self, v: &ExtensionVersion) -> bool;  // meta readable, digest, api_stamp, every file's hash
    pub fn load(&self, v: &ExtensionVersion, m: &Manifest) -> Result<Prepared, BuildFail>;
    pub fn remove(&self, name: &str, version: Option<&str>);
}
pub struct BuildDeps { pub packages: Arc<PackageStore>, pub base: Arc<BaseTree>, pub converter: Arc<dyn Converter> }
// loader.rs
pub fn prepare_built(snap: &Snapshot, m: &Manifest, js: BTreeMap<String, String>, entries: Vec<String>,
    test: Option<String>) -> Prepared;
```

The import map's export names never hold `default` (`jsbuild/derived.rs` drops it), so `make` adds `default` to the
names of `node:path`, which the converter needs to re-export it.

`make` reads the snapshot's `LOCK_FILE` through `Declared`/`Lock`, leaves the lock and skill folders out of
`files`, and takes `shared` from `derived::current().import_map` (`specs`, and `test` when there is a test).
`Prepared::former_tool_names` scans the snapshot's own sources for a built version. A built version's test module
is its `test.mjs`. `is_stale(v)` also holds for `v.bundled && !builds.current(v)`, and `retest` makes and keeps the
build before testing it, so a rebuild happens in the retest pass, outside the load timeout, and on turn-on.
`ExtensionStore::delete` and its sweep remove builds no row with `bundled` names.

A rebuild refused for memory leaves the version on and unloaded, with a load error that gives both numbers. It is
tried again at the next start and when the user turns the version on, with no reinstall.

- [ ] **Step 1: failing tests** (`core/pidroid-core/tests/ext_packages.rs`, registered in `integration.rs`): a rebuild
  with too little memory gives both numbers, and succeeds at the next start and on turn-on once there is memory; a
  bundled version placed and activated runs its tool; delete removes the build; a removed or altered build file is
  rebuilt at the next start with the mock registry stopped, and the tool runs; a stale `api_stamp` rebuilds; a
  package missing from the store leaves the version on, unloaded, with a load error naming the package; an
  unbundled version with unused `dependencies` and a lock loads as before.
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes, with `ext_loader`. **Step 5:** commit
  `Extensions: load a version from its build`.

### Task 9: Propose with packages

**Files:** modify `ext/proposal.rs`, `ext/review.rs`, `ext/tests.rs` (add
`ExtTests::run_built(&self, p: Prepared) -> Result<TestReport, TestError>`).

**Produces:** `ProposalCard.packages: Option<PackagesSummary>` (`#[serde(default)]`); the test line
`run after the download, before anything is installed`.

In `ext_propose` and in `Kind::prepare`: when `needs_packages`: no lock is refused with "`package.json` asks for
packages and there is no `package-lock.json`." ; a bad lock is refused with `NpmLockError`'s text. When every entry is
stored, `make` the build and `run_built` (a build error is the tool error); else skip the tests. The diff leaves
`package-lock.json` out when the manifest needs packages (the Packages section lists all it brings): both the card
(`proposal::card`) and the paged diff (`ui/review.rs` `card_spool`) take their two file sets from one function, so
their digests agree. `summarize` compares with the previous version's lock when it had one; every string goes through
`clean`. A card built again (`ext::review::rebuild`) summarizes again, so `card` reaches the package store and the
running versions itself.

- [ ] **Step 1: failing tests** in `tests/ext_packages.rs`: the card lists asked and other packages and is not
  blocked with nothing stored (no registry request is made); with all stored the test line is the passed run; a
  failing test then makes no card; missing and inconsistent lock refused; the diff has no lock lines; an extension
  without packages gets `packages: None` and the same card as before.
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes, with `ext_propose`. **Step 5:** commit
  `Extensions: propose with packages`.

### Task 10: Core work keeps the foreground service

**Files:** create `awake.rs`; modify `app.rs` (waker task), `agent.rs` (config).

Only work the user started may take a hold: an install they allowed, and the rebuild of their extensions after their
own update or restore. The module says so. Keep it to the three functions below.

**Produces:**

```rust
#[derive(Clone, Default)]
pub struct AwakeHolds { /* a watch::Sender<usize> */ }
impl AwakeHolds {
    pub fn hold(&self) -> AwakeHold;                 // released on drop
    pub fn held(&self) -> bool;
    pub fn subscribe(&self) -> watch::Receiver<usize>;
}
```

While held, the plan is computed as if `WakeState.active`, so the service and wakelock are on, the agent is not
suspended, and the awake cap still applies. The waker task applies a plan on every change of the count. `App` owns
one and passes it to the agent; the retest pass holds one around a rebuild.

- [x] **Step 1: failing tests** in `tests/app.rs` with `RecordingPlatform`: an idle app applies `service: true` on
  `hold`, `OFF` on drop; a held app with no UI is not suspended; `Stop` (paused) still wins.
- [x] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes. **Step 5:** commit `Waker: core work can hold
  the service`.

### Task 11: Install: download, build, test, place

**Files:** create `ext/install.rs`; modify `ui/review.rs`, `ui/app.rs`, `ui/api/approval.rs` (`stop_review`), `ext/review.rs` (`apply`), `app.rs`
(running installs; cancel them on shutdown, restore and close).

**Produces:**

```rust
pub struct Running { pub progress: String, pub stop: Arc<AtomicBool> }   // App: Mutex<HashMap<ReviewId, Running>>
/// Everything an install with packages does before anything is installed. Holds no agent slot.
pub async fn prepare_install(deps: &InstallDeps, review: &Review,
    progress: &(dyn Fn(String) + Send + Sync), stop: &AtomicBool) -> Result<Staged, Failure>;
```

An accepted review whose card has packages (`ui/review.rs` `answer_review_in`, after the card still stands and
`start_apply`): the spawned apply, which otherwise holds the slot throughout, takes it only to clone `InstallDeps` (broker,
private fetch, converter, stores, `ExtTests`); release it; take `AwakeHolds::hold`; `add` the lock's entries
(progress `Downloading 2 of 5: yaml@2.9.1`), `make` (`Building`), `run_built` (`Testing`); take the slot again, check
it is the same agent's store, and run `Kind::apply`, which calls `place(id, true)`, `keep`, then activates. A failed
activation removes the build with the version. With another agent or none, the row stays applying and the next start
puts it back to waiting (the kind's `recover`, run by `review::resume`, as for the other kinds).

Stop is not an answer, so it is a call of its own: `stop_review(id)` (`App::stop_apply`) sets `stop` on a review being
applied that has a `Running`, and does nothing otherwise. `answer_ask` still refuses an ask that no longer waits. A
stopped or failed install goes through `Kind::failed`, which records the ask's `Reopened` event: the review returns to
waiting, with reason `Stopped.` and retry on for Stop. Failures: `PackageError`, `PackagesBuildError` and a
failed test give their own text; retry is true except for a refused package, a build refusal and a failed test.
Progress changes call the store's `touch()`.

- [x] **Step 1: failing tests** in `tests/ext_packages.rs`: approve downloads, installs and the tool runs; with the
  mock stopped it fails naming the package, the previous version still on, then succeeds on retry; wrong bytes; a
  failing test installs nothing and leaves no build; a second turn of `App::shutdown` returns while a download
  stalls; Stop during a stalled download ends within seconds, nothing in either `staging/`; the platform saw
  `service: true` during and `OFF` after.
- [x] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes, with `ext_propose` and `app`. **Step 5:** commit
  `Extensions: install from a lock`.

**As built.** `Running.stop` is a `Stopper` (a flag with a wake-up), so a stalled download ends at once. **Stop** works
until the version is about to be placed; `App::install_state` gives the card the progress line and whether it can
still stop. A failure says which version is still on. `recover` turns the previous version back on only when something
of the new one was placed, or the review has no packages: during a download the user may have turned it off. The bridge
is regenerated for `stop_review`.

What is installed is checked again, under the activation lock, when the version is about to be placed: a deleted or
switched version withdraws the review, and any other change (turned off or on) returns it to waiting with a new card.

### Task 12: The card

**Files:** modify `ui/api/types.rs`, `ui/review.rs`, `ui/lib/trusted/review_card.dart`, `ui/lib/gateway/{gateway,
rust_gateway}.dart`, `ui/lib/settings/version_page.dart`, generated bridge files; test `ui/test/review_card_test.dart`,
`ui/test/fake_gateway.dart`. The conversation and the Inbox's one list both draw `ReviewCard`, so the card is the
only screen.

**Produces:** `UiReviewSection.folded: Vec<UiReviewLine>` (shown by `Show all <n> packages`), `UiReview.progress:
Option<String>`, `UiReview.can_stop: bool`.

Section `packages`, title `Packages`, after `capabilities`: the asked lines; `and N more they need`; `From npm.`;
`Download size: not known yet (N packages)` or, with all stored, `Nothing to download.`; each warning;
`This code runs as part of the extension, with the extension's permissions and no more.` Folded: the other packages.
Warnings are never folded. While applying: the progress line under the title and, when `can_stop`, one **Stop**
button (calls `stopReview(id)`) in place of Dismiss. `folded` is part of the card's content key
(`_sections`); `progress` is not, or each change of it would disarm Stop before it could be tapped. Stop is not
disabled by what disables the answers while applying. Turning on an installed version that is older than the
active one and `bundled` shows: `Data written by a newer version may not be readable by this one.`

- [x] **Step 1: failing tests:** Rust `ui/review.rs` unit test of the section's lines; widget tests: the folded list
  opens on a tap; warnings visible without one; Stop shows while applying and calls `stopReview`.
- [x] **Step 2:** fail. **Step 3:** implement; regenerate the bridge (`commits-and-generated-code.md`).
- [x] **Step 4:** `flutter test`, `cargo nextest run -p pidroid-core review`. **Step 5:** commit `UI: packages on the
  install card`.

**As built.** The button reads `Show all packages`. The "more they need" line counts those that changed. Sizes are
those of the stored packages; for the others the card says how many and that their size is not known yet (D7). The
line about older versions is in Settings → Extensions (`extensions_page.dart`); `UiExtensionVersion.bundled` is new.

### Task 13: Backups carry the packages

**Files:** modify `export.rs`, `export/compose.rs`, `datadir.rs` (`SWAPPED`), `jsbuild/packages/{store.rs,mod.rs}`.

**Produces:** `PackageStore::tarball(&Integrity) -> Option<PathBuf>` (a stored entry's `pkg.tgz`, else
`incoming/<hex>.tgz`); `add` uses an incoming file, hashed again, instead of downloading (and removes it once
committed, or if its hash is wrong).

Export: for every `bundled` row, read its lock and append `packages/<hex>.tgz` once per hash (a package not found is
logged and left out). Package files are copied as streams, never held whole, in export and restore, and what a restore
writes counts against the core's one storage reserve (`disk_space::RESERVE_BYTES`, claimed through `DiskSpace`). Restore: `check_entry` accepts `packages/<128 hex>.tgz` files and unpacks nothing;
`SWAPPED` gains `("packages/incoming", "packages-incoming")`, swapped with the Extensions part. A rebuild (Task 8)
therefore first runs `add` over its lock with nothing to download.

- [x] **Step 1: failing tests** in `tests/backup.rs` / `export.rs`: export, restore into an empty data dir with no
  registry, start: the extension is rebuilt and its tool runs; a restore without the Extensions part keeps the
  device's; a tampered member installs nothing and the version reports the package; `packages/../x` and a non-hex
  name refused; the interrupted-restore recovery test covers the new swap.
- [x] **Step 2:** fails. **Step 3:** implement (`ExtBuilds::make` calls `add` when an entry is not stored but its
  tarball is incoming). **Step 4:** passes, all backup and export tests. **Step 5:** commit `Backups: carry
  packages`.

**As built.** A restored file is stored by `add_incoming`, which needs no network and no broker, so `ExtBuilds::make`
calls it directly and `add` calls it before downloading.

### Added after review: what the builds needed on real phones

The converter's memory estimate is measured on an emulator only, and there is no phone visit, so each memory-limited
build records its estimated need, the free memory read, its outcome (built, not started, ran out, stopped, failed) and
the converter's peak growth (`jsbuild/packages/memory.rs`). Diagnostics shows them and the bug report carries them, so
the owner's ordinary use of 2.6.0 gives the reading.

### Task 14: Docs, emulator, review, PR

**Files:** `runtime-js/agent-docs/docs/extensions.md`, `scripts/emulator-selftest.sh` docs if a suite is added.

- [ ] **Step 1:** docs: `dependencies` need a `package-lock.json` (v3); shared packages go in `peerDependencies`;
  `node:path`; what a package may not be. Replace "`dependencies` are ignored, never installed".
- [ ] **Step 2:** emulator (`emulator-chat-reply.md`, `runcloud-emulators.md`): write a draft using `yaml` 2.9.1 with
  its lock by scripted tool calls; Install (real registry); run its tool; leave the app during Install of
  `isomorphic-git`'s set and check the service notification and that it finishes; airplane mode: turn an older version
  back on, export, clear storage, restore, run the tool. Confirm no emulator is left running. Record times and the
  converter's outcome.
- [ ] **Step 3:** `scripts/pr-checks.sh`. **Step 4:** fresh reviewer against the spec, amendment,
  `docs/architecture.md` and Review Focus. **Step 5:** PR with "New surface" above and the release notes
  (`resolvePath` deprecated). Tickets: close pid-1l8y and pid-u9h8 with the merge; note on pid-vdfw that the look-up
  gives sizes and publish dates to `summarize` (D7) and writes `package-lock.json` into the staged snapshot (D1); note
  on pid-g9js about unused packages.

## Open questions

1. The amendment's memory estimate (48 bytes per byte) and `BUILD_STALL` are unmeasured on a phone and on real
   package code; does the owner's phone check (with pid-alfp) happen before the release?
2. pid-g4yv (time zone in `Date`/`Intl`) is not in this plan but must ship with packages.

Settled by the architect's review: `resolvePath` stays as a deprecated alias (Task 6); a phone that cannot rebuild for
lack of memory is acceptable with both numbers shown and the rebuild retried (Task 8).

## Where the design does not hold

- **4.2/5.1, "built and tested after Allow":** today's review refuses a failing suite before a card, and re-tests on
  API changes. With packages that is only possible when all are stored (D5).
- **5.1 sizes before Allow** need the network and a permission that only the look-up (pid-vdfw) asks for (D7). Until
  then requirement 3 is not met, so this cannot ship without pid-vdfw.
- **Apply holds the agent slot**, and the shared review has no Stop or progress; a download install needs both
  (Tasks 11, 12).
- **Nothing gives core work the foreground service**: the wake plan follows the agent only (Task 10).
- **A built file has a hard ceiling** of one runtime frame (16 MiB) and the engine's heap; the amendment removes the
  32 MiB output cap without naming either (Task 7).
- **5.6, "old versions keep loading":** a lock in the files does not say a version is bundled, so a stored flag is
  needed (D2).
- **5.6, "no storage migration":** the `bundled` column is one (D2).
