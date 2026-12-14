# PiDroid v2 Phase 7: Editing PiDroid's own JS on the phone, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** PiDroid's own JS (`runtime-js/src`, the 17 built-ins included) is built, compiled and loaded on the phone from source plus an editable overlay, and approved edits flow back to git as a pull request.

**Architecture:** The APK ships TypeScript source and the npm files the build reads, never a compiled bundle. Rolldown (Rust), in the isolated converter, bundles the effective tree (base plus overlay). The runtime child compiles each module to QuickJS bytecode and loads bytes the core hands it. The core keeps a bytecode cache keyed by tree hash, Rolldown, QuickJS and interface versions; the APK build prefills its first entry. Edits go through drafts, a Rust-side candidate build, a smoke suite, a diff card, and an install at the next idle moment, with generations, a boot watchdog and rollback.

**Tech Stack:** Rust (`rolldown` 1.5.0 and `rolldown_plugin` 1.5.0, `rquickjs` =0.14.0, existing `oxc`), TypeScript runtime-js, Flutter (card, Settings), Kotlin (none expected), run.cloud emulator.

**Spec:** `docs/superpowers/specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md` (binding, including "Controller's calls after the builder check" and the prefilled-cache paragraph).

## Upstream check (2026-12-12, CLAUDE.md "check upstream")

- crates.io API, `rolldown` and its `rolldown_*` crates: **1.5.0**, published 2026-12-10, the latest. MIT. Repo `github.com/rolldown/rolldown`.
- `rolldown-1.5.0/Cargo.toml`: edition 2024; depends on `oxc` **0.162.0**, tokio-style async (`Bundler::write` is async), `rayon`, `rolldown_fs` (features `os`, `memory`). **The workspace pins `oxc =0.158.0`** (`core/Cargo.toml:77`), so Task 1 decides how the two meet (R3).
- `rolldown-1.5.0/src/lib.rs` and `examples/basic.rs`: `Bundler::new(BundlerOptions { input, cwd, .. })`, `bundler.write()` / `generate()`; `BundlerBuilder::with_options(..).with_plugins(Vec<SharedPluginable>)`; `BundleFactory::create_bundle_with_fs<Fs: FileSystem + Clone>` (`src/bundle/bundle_factory.rs:171`) takes a file system, so an in-memory tree (`rolldown_fs` feature `memory`) may avoid files in the isolated converter (Task 1 checks it).
- `rolldown_plugin-1.5.0/src/plugin.rs:33`: `trait Plugin` with `name`, `resolve_id`, `load`, `transform`, `render_chunk`, `generate_bundle`, `register_hook_usage`. `HookResolveIdOutput.side_effects: Option<HookSideEffects>` carries what `unusedPrelude` does today. `BundlerOptions` (`rolldown_common/src/inner_bundler_options/mod.rs`) has `platform` (`Node|Browser|Neutral`), `external`, `resolve` (aliases, `mainFields`-style conditions), `inject: Vec<InjectImport>` (`Named|Namespace`, for the `buffer` inject), `entry_filenames`, `chunk_filenames`, `code_splitting: Option<CodeSplittingMode>` (default `Bool(true)`), `treeshake`, `minify`.
- Android: Rolldown's CI (`.github/workflows/reusable-release-build.yml`, `packages/rolldown/package.json`) builds `aarch64-linux-android` and `armv7-linux-androideabi` for its NAPI binding. **`x86_64-linux-android`, the emulator ABI, is not an upstream target**: Task 1 proves it.
- Read for the existing JS build: `runtime-js/build.mjs`, `runtime-js/build-plugin.mjs`, `core/runtime/build.rs` (`compile_module`: per-module `Runtime`, `BuiltinResolver`/`BuiltinLoader`, `strip_source`, `strip_debug: false`).

## Global Constraints

- One loading path: no precompiled bundle in the APK, no fallback bundle. Tests, debug and release builds all build the base through the same Rust build code. `debug_boot_from_source` and the embedded `BUNDLE` source go away.
- Pre-release data policy (CLAUDE.md): every changed stored format bumps its version, refuses older data with a clear "delete the data dir" error, and has no migration. One current schema.
- Dependencies (CLAUDE.md): `rolldown` is widely used (Vite's bundler), allowed. Android uses Jetpack only. Ask the owner before any other new third-party crate or package.
- Testing cadence (CLAUDE.md): each task runs only its focused tests (`cargo nextest run -p <crate> <filter>`, `npm test -- <file>`, the affected `flutter test`). The full `scripts/test.sh` and emulator journeys run at the end of the phase (Task 21) and at the milestone after Task 12 (candidate pipeline complete).
- Cloud sessions: before Flutter, Android or emulator runs: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
- Emulator rules (CLAUDE.md): upload APKs with the `runcloud` CLI, not the MCP upload tools (`npm i runcloud@0.2.232` in a scratch dir; `export NODE_USE_ENV_PROXY=1 NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt RUN_CLOUD_API_KEY=rc_dummy`; `npx runcloud asset push --name <name> --json <file.apk>`). The asset id is the appId. The emulator is Android 16 (API 36, `sdk_gphone64_x86_64`); a higher minSdk fails with a misleading `api_origin_unavailable`.
- Release build keeps `scripts/release-check.sh` green with no test hooks. Rolldown, like oxc, lives only in `libpidroid_convert.so`.
- Interface version: one integer, in Rust and in `runtime-js/src`. Mismatch refuses the overlay and boots the base.
- Gates (spec): cached boot no slower than today's bytecode boot plus 10%; first build under 20 s with a progress screen.
- Copy and error text may be written without owner approval (CLAUDE.md).
- Commits: explicit paths, never `git add -A`; each message ends with the two attribution lines the session supplies. **No `git push`** unless the coordinator says so.
- Native pieces allowed in this phase (spec): GitHub token field in Settings, the first-build progress screen, the rollback list. Nothing else native beyond the card.

## Rulings (the plan's choices, with the controller's rulings of 2026-12-12 recorded on each)

The controller overruled R1 in part (below) and approved R2 to R9 and the minor items (one `build-config.json`; Node dev scripts use the Rust CLI; `debug_boot_from_source` and the embedded `BUNDLE` source removed).

- **R1 (controller: overruled in part) Derived artifacts come from the on-device build.** Changing the agent's tools and behaviour from the phone is the owner's first priority, so an edit that adds or changes a built-in's tools, tool views, the import map or skills works without an APK. Per artifact, as chosen here:
  - **Built-ins list (names and tools; also the non-directory names `fit-images`, `image-budget`, `tool-search`, `debug-tools`, which move from `build.mjs` into `build-config.json` `otherExtensions`):** the **runtime computes it at boot** from the registry (`describeDerived().builtins`, pure, no host calls). Rust's `ext::BUILTIN_EXTENSIONS`, `builtin_extensions()` and `is_reserved_name` read a `DerivedRegistry` filled from the cache entry's `derived.json`, no longer `include_str!`. The directory name and `package.json` name agreement of `checkBuiltins` is checked in Rust by the bundle step.
  - **Import map (virtual specs' export names, test specs, `pidroid:*` keys, API stamp):** the **runtime computes the export names** (`describeDerived().importMap`, from the bundle's own `virtualModules` and `testModules` namespaces, which `test/extensions.test.mjs` already treats as equal to Node's); **Rust adds the package versions** from the tree's `package.json` files and the map hash, giving the stamp. Replaces `IMPORT_MAP` and `api_stamp()`'s static.
  - **Tool views (`pidroid.toolViews` in each built-in's `package.json`):** the **Rust bundle step derives them** (a JSON read of each built-in's `package.json` in the tree). Component validation against the catalog (`validatePayload`) moves to a smoke step (`tool_views`, JS); Rust's existing icon, summary-placeholder, shape and size checks run in the candidate build.
  - **Built-in skills (today `dist/skills.json` and `dist/resources/skills/`):** the **runtime computes them at boot** (`describeDerived().skills`: the `a2ui` skill's `SKILL_NAME`, `SKILL_DESCRIPTION`, `skillFiles()`, which the bundle already contains). The `skills` built-in stops importing `dist/skills.json` and reads the boot value; Rust installs the skill files under `/resources/skills` from the cache entry (stamped with the cache key, swapped atomically), and the resources archive no longer carries `skills/`.
  - **A2UI catalogs stay build-time** (they describe Flutter components, which need an APK anyway). The candidate compares the booted `pidroidCatalog()` and `chartsDocument()` digests with the embedded `a2ui-catalog.json` and `a2ui-charts-catalog.json`; a difference **refuses the card** with `This edit changes the A2UI component catalog, which needs a new version of PiDroid (the app draws those components).`
  - **Dev-time only, output checked in:** type generators (`gen:types`, `gen-builtins`, `gen-device-sources`, `json-schema-to-typescript`) stay Node scripts; their outputs (`src/generated`, `providers.generated.ts`) are source in the tree and are what the phone builds. `codemode-prelude.js` and the rest of `dist/resources` (agent docs, vendored examples, package sources) do not come from `runtime-js/src`, so they stay build-time.
  - Proof test: an overlay adding a new tool to a built-in builds, passes the smoke suite, is listed in the registry and is callable (Task 12 at candidate level, Task 14 end to end).
  - This is its own task (Task 8a) rather than growth of Tasks 8 or 12.
- **R2 Which npm files ship (controller: approved; library additions belong to Phase 9).** Not the 494 MB production tree: the **input closure** of the base build, i.e. every file Rolldown read (module graph plus each `package.json` it consulted), recorded in the manifest at APK build time (about 10.7 MB from `dist/agent.meta.json` today). An edit importing a package file outside the closure fails to build with "not in the APK; npm upgrades come later". Task 1 measures the size.
- **R3 oxc versions (controller: approved).** Bump the workspace to oxc 0.162.0 and port `transpile.rs` to that release's `oxc_transformer/examples/transformer.rs`, keeping one copy of oxc in `libpidroid_convert.so` (Task 2a).
- **R4 The converter has no files (controller: approved, fallback named).** Android's `ConvertService` is isolated, so the tree travels as an in-memory tar and Rolldown uses `rolldown_fs` `memory`. If Task 1 shows that does not work, the fallback is an extraction into a private temp dir inside the converter process, and the plan's Task 5 says which.
- **R5 Where QuickJS compiles (controller: approved: the child compiles; the core caches the bytes and hash-checks them on every hand-back).** In the runtime child (spec A.3), through two new wire messages (`CompileBundle`, answered with bytecode). The core, which already forwards bytes for `LoadModule`, stores them in the cache and later hands them back in `LoadBytecode`. The core checks each cache file's SHA-256 against the cache index before it hands it to the child.
- **R6 Smoke needs a model with no test hooks (controller: approved).** The smoke suite is a JS export (`runtime-js/src/smoke.ts: runSmoke`) that drives pi-ai's `providers/faux` (already in the sandbox import map, `TEST_SPECS` in `build.mjs`) in a sandbox runtime child; it ships in release builds and is a module of the candidate bundle itself.
- **R7 "Idle" (controller: approved).** The runtime restarts only when the agent reports no turn running (the same signal storage recovery uses before `restart`, `agent.rs`). If none is exposed, Task 14 adds `AgentHandle::when_idle()`. The card says "Applies when the agent is idle".
- **R8 What "recorded base commit" means (controller: approved, ancestor-of-main check included).** Each overlay generation records `base_commit` = the build commit it was made against, re-stamped when Task 16 keeps a file across an APK update (a kept file's base hash is unchanged, so its base content is the same at both commits). `open_pull_request` branches from that commit and refuses `unknown`, `-dirty` and commits not an ancestor of `main` (`GET /repos/garyp/pidroid/compare/{commit}...main` reporting `ahead` or `identical`).
- **R9 Gate reading (controller: approved; 557 ms reading fine; APK size reported, not gated).** Cached boot is gated at 868 ms x 1.10 = **955 ms**. The 506 ms preinstalled-extensions median is reported and held to 506 x 1.10 = **557 ms** on the matching scenario (my reading of "against 868 ms and 506 ms"). The APK size delta has **no numeric gate in the spec**: it is recorded and reported, and the controller decides.

### After Task 1 (spike passed every gate; results in `2026-12-12-pidroid-v2-phase7-spike-results.md`)

- **R2 measured:** the closure is 1,270 files, 10.9 MB raw, 2.17 MB as tar.gz, and builds on its own. It needs 39 `package.json` files that esbuild's metafile does not list, so `inputs` must come from what Rolldown reads, not from the old metafile.
- **R4 measured:** `rolldown_fs` `memory` works; the extraction fallback is not needed.
- **Limits for `Op::Bundle` (Task 5):** desktop `RLIMIT_AS` 2 GiB (1 GiB passed with little room), a 30 s deadline (cold build measured 0.81–0.94 s), no extra cap on Android.
- **Toolchain:** Rolldown 1.5.0 needs rustc 1.98; Task 2a bumps the repo toolchain with the oxc bump.
- **Packaging:** `cargo ndk` also emits `liboxc_sourcemap-*.so`; Tasks 5 and 9 keep it out of the APK, and `release-check.sh` greps for it.
- **Tests:** `bundle.test.mjs`'s `chunks_split_per_api` reads esbuild's metafile; Task 3 points it at the CLI's `manifest.json` and `inputs.json`. A plugin's `ctx.resolve` returned NotFound for relative specifiers in the spike; Task 2 resolves relative specifiers against the importer itself.
- **APK size:** +7 to 8 MB compressed is an upper bound from parts; Task 9 records the real figure.
- **Order:** Task 6 runs before Task 4 (Task 4's manifest records `INTERFACE_VERSION`). `pidroid-bundle` gets a `build` feature (Rolldown, plugins, `build_agent`, `derive_static`, the CLI), off by default; `Tree`, `tree_hash`, the tar code and the error and output types need no feature, so `pidroid-core` depends on it without Rolldown and only its tests enable `build` (global constraint: Rolldown only in `libpidroid_convert.so`).

### Owner, 2026-12-12 (PR #112 review): two a2ui items join Task 8a

- **a2ui is an ordinary built-in.** `catalog.ts` builds the PiDroid catalog from web_core's plain `src/v1_0/schemas/catalogs/basic/catalog.json` (no DOM), not from `basicCatalog`, so the runtime imports it directly and `build.mjs`'s separate Node bundle of the a2ui files goes away.
- **Our own skill text is plain Markdown.** `SKILL.md`'s body and the chart example become `.md` files in `src/builtins/a2ui/` (imported as text); the upstream-generated parts (`core.md`, `components.md`, `functions.md`, `guidelines.md`, `charts.md`) stay generated by `SkillGenerator` at boot (`describeDerived().skills`).

## Review Focus

- An edit that does not build, will not compile, or throws at module load (syntax error, missing import, import cycle): the card never appears, the base keeps running, the agent gets the error text. Tested in Task 12.
- An edit that boots but crashes or hangs the runtime at every start: two failed boots boot the base and park the overlay with an Inbox item, and Settings can still roll back. Tested in Task 15.
- Power loss or a kill between "approve", "write the new generation" and "restart": exactly one consistent generation is active afterwards, never half of a snapshot. Tested in Tasks 10 and 14.
- The converter is killed (out of memory) or the phone is low on storage during the first build: a clear retryable error screen, no crash loop, the overlay (if any) untouched. Tested in Tasks 8 and 5.
- An edit that adds a tool to a built-in, renames a built-in, or breaks a tool view: the registry, import map, tool views and skills follow the build (R1); a bad tool view or a directory and package name mismatch fails the candidate with the text; a catalog change is refused with its plain reason; never a silent mismatch between Rust's registry and the running JS. Tested in Tasks 8a and 12.

## File structure (new and changed)

- Create `core/bundle/` (crate `pidroid-bundle`): `src/lib.rs` (`Tree`, `build_agent`, `build_node_module`, `tree_hash`), `src/config.rs` (reads `runtime-js/build-config.json`), `src/plugins.rs` (`pidroid-modules`, `unused-codemode-prelude`), `src/checks.rs` (banned-input and prelude checks), `src/bin/pidroid-bundle.rs` (host CLI).
- Create `runtime-js/build-config.json` (shims, aliases, `PIDROID_MODULES`, `PUBLIC_BUILTINS`, banned paths: the single copy of today's `build-plugin.mjs` constants, read by Rust and by the Node tests).
- Modify `core/convert-wire`, `core/convert` (`Op::Bundle`), `core/pidroid-core/src/convert.rs` (client), `core/pidroid-core/src/jni` and the Kotlin `ConvertService` limits if needed.
- Create `core/pidroid-core/src/jsbuild/` (`mod.rs` boot pipeline, `source.rs` base tree install, `cache.rs`, `overlay.rs`, `generations.rs`, `candidate.rs`, `reconcile.rs`, `watchdog.rs`).
- Modify `core/runtime` (`wire.rs`, `child.rs`, `runtime/quickjs.rs`, `bundle.rs`, `build.rs`: embedded bytecode removed), `core/pidroid-core/src/runtime_child/remote.rs`, `agent.rs`, `export.rs`, `ui/api`.
- Create `runtime-js/src/builtins/source-edit/` (`edit_source`, `propose_source_change`), `runtime-js/src/builtins/github/`, `runtime-js/src/smoke.ts`, `runtime-js/src/interface-version.ts`.
- Create `ui/lib/trusted/source_card.dart`, `ui/lib/settings/source_page.dart` (rollback list), edits in `ui/lib/settings/secrets_page.dart` (token field), a first-build progress screen in `ui/lib/home/`.

---

### Task 1: Spike, hard gate (Rolldown in the converter on Android, build base on the emulator, measure)

**This task is a hard gate. If Rolldown does not cross-compile for `aarch64-linux-android` and `x86_64-linux-android`, does not fit the converter, or misses any gate below, STOP. Write the numbers into the results file, commit it, and hand control back to the controller, who takes them to the owner. Do not start Task 2.**

**Files:**
- Create (throwaway, not committed): `core/spike-rolldown/` (a standalone crate outside the workspace members; a bin plus a `cdylib` with one JNI entry; depends on `rolldown =1.5.0`, `rolldown_fs` `memory`, `rquickjs =0.14.0`).
- Create (committed): `docs/superpowers/plans/2026-12-12-pidroid-v2-phase7-spike-results.md`.

**Interfaces:**
- Produces: the numbers the later tasks rely on, and the R2 and R4 facts (R3 is decided).

**Gates (from the spec, confirmed or revised by the controller):**
- G1: Rolldown 1.5.0 builds for `aarch64-linux-android` and `x86_64-linux-android` with the repo's NDK r30 flow (`scripts/build-android-libs.sh` environment: `LIBCLANG_PATH`, versioned triple), and runs on the emulator.
- G2: Rolldown runs inside the converter's limits, or the raised limits needed for the build op are named (memory and time), and it works with files absent (R4).
- G3: A cached boot is **no slower than 868 ms + 10% = 955 ms**; the preinstalled scenario no slower than **557 ms** (R9). Baselines re-measured the same session on the same emulator, because medians drift.
- G4: A first build (Rolldown plus QuickJS compile of all modules, cold, no cache) takes **under 20 s** on the emulator.
- Reported, not gated (R9): APK size delta, the closure size (R2), peak memory, the arm64 estimate.

- [ ] **Step 1: Read upstream** `rolldown-1.5.0/src/bundle/bundle_factory.rs` (`create_bundle_with_fs`), `rolldown_fs-1.5.0/src/memory.rs`, `rolldown_plugin-1.5.0/src/plugin.rs`. Record in the results file whether the resolver (`rolldown_resolver::Resolver<Fs>`) works over `MemoryFileSystem` (package `exports`, `mainFields`, symlinks absent).
- [ ] **Step 2: Host build.** In the spike crate, `fn spike_build(tar: &[u8]) -> Output` loads the closure of `runtime-js/dist/agent.meta.json`'s inputs plus `runtime-js/src` into a `MemoryFileSystem`, runs Rolldown with `platform: Neutral`, `code_splitting` on, aliases and inject mirroring `build.mjs`, the two plugins ported as the minimum (`pidroid:*` virtual modules, `unusedPrelude`). Run it on the host. Expected: the output has an `agent.mjs` entry and lazy chunks, and `node --test` of `runtime-js/test/bundle.test.mjs` passes against it.
- [ ] **Step 3: Cross-compile** with `cargo ndk` for both ABIs. Build against oxc 0.162.0 (R3, approved) and record the binary-size cost of the single copy and any other dependency conflicts, `mimalloc`/`rayon`/threads behaviour in an isolated process, and the `.so` size next to today's `libpidroid_convert.so`. If one ABI fails to build, record the error and stop (G1).
- [ ] **Step 4: Compile step.** In the spike, compile every output module with `rquickjs =0.14.0` exactly as `core/runtime/build.rs::compile_module` does. Time it on the host.
- [ ] **Step 5: Emulator run.** Start a run.cloud Android emulator (CLAUDE.md flow). Run the spike on it: first through `runcloud android` shell support if the CLI has it, otherwise through a temporary JNI entry reached from the debug APK's `SelfTestActivity`. Record: Rolldown build wall time (3 runs, median), peak RSS, QuickJS compile wall time, bytes in and out, and what the converter's address-space and time limits (`convert.rs`) would have to be. arm64 is not available on run.cloud: report the host-measured ratio and say plainly it is an estimate.
- [ ] **Step 6: Boot measurement.** Build a debug APK whose embedded bundle (`runtime-js/dist/agent`) is Rolldown's output instead of esbuild's (temporary local change, not committed). Run the Phase 4 perf boot measurement (`core/pidroid-core/src/perf.rs`, the same journey that produced 868 ms and 506 ms) on the same emulator, for the esbuild APK and the Rolldown APK, 5 runs each, medians. Measure separately the extra cost of reading the bytecode from a file instead of `include_bytes!`.
- [ ] **Step 7: Size.** Build release-style APKs with and without a resource archive of source plus closure (`resources.rs` style tar.gz) in place of embedded bytecode; report the APK size delta and the compressed closure size.
- [ ] **Step 8: Write the results file** with a table per gate (value, gate, pass or fail), the R2 and R4 facts, and the failures' errors verbatim. Commit it by path.

```bash
git add docs/superpowers/plans/2026-12-12-pidroid-v2-phase7-spike-results.md
git commit -m "docs: Phase 7 spike results (Rolldown on Android)"   # + the two attribution lines
```

- [ ] **Step 9: Decision.** All of G1-G4 pass: continue to Task 2, and note the measured R2/R4 facts in this plan's rulings section (small commit). Any fails: STOP and report to the controller with the results file.

---

### Task 2a: Bump oxc to 0.162.0 (R3)

**Files:**
- Modify: `core/Cargo.toml:77-80` (`oxc`, `oxc_codegen` to `=0.162.0`), `core/Cargo.lock`, `core/convert/src/transpile.rs`, `core/deny.toml` if needed.
- Test: the existing `core/convert` transpile tests and `core/pidroid-core/src/ext/transpile.rs` tests.

**Interfaces:**
- Produces: the same `transpile::transpile(path, source) -> Result<String, String>`; one copy of oxc in the workspace, which Task 2 relies on.

- [ ] **Step 1: Read upstream.** `oxc_transformer/examples/transformer.rs` at 0.162.0 and the 0.158 to 0.162 changelogs for `Parser`, `SemanticBuilder`, `Transformer::build_with_scoping`, `Codegen`; note the API changes in the commit message.
- [ ] **Step 2: Failing test** `core/convert/tests/one_oxc.rs::one_oxc_in_the_tree`: `cargo metadata` lists exactly one `oxc` package version, and it is `0.162.0`. Run the existing transpile tests to see what the bump breaks: `cargo nextest run -p pidroid-convert transpile`; expected FAIL.
- [ ] **Step 3: Port** `transpile_here` to the 0.162 API. `MAX_NESTING` and `STACK_BYTES` stay; re-run their deep-input tests and update `STACK_BYTES`'s doc comment if the measured need moved.
- [ ] **Step 4: Run** `cargo nextest run -p pidroid-convert -p pidroid-core transpile ext`; expected PASS.
- [ ] **Step 5: Commit** by path.

---

### Task 2: The `pidroid-bundle` crate (Rolldown build of a tree, ported plugins, host CLI)

**Files:**
- Create: `core/bundle/Cargo.toml` (member of `core/Cargo.toml`; `rolldown = "=1.5.0"`, `rolldown_plugin = "=1.5.0"`, `rolldown_fs = { version = "=1.5.0", features = ["memory"] }`, `tokio` rt, `sha2`, `serde_json`; must not depend on pidroid-core), `src/lib.rs`, `src/config.rs`, `src/plugins.rs`, `src/checks.rs`, `src/bin/pidroid-bundle.rs`.
- Create: `runtime-js/build-config.json`.
- Modify: `core/deny.toml` (new crates' licenses and advisories pass), `core/Cargo.toml`.
- Test: `core/bundle/tests/build.rs`, `core/bundle/tests/plugins.rs`.

**Interfaces:**
- Produces:
  - `pub struct Tree { pub files: BTreeMap<String, Vec<u8>> }` (paths relative, `/`-separated: `src/**`, `node_modules/**`, `build-config.json`); `impl Tree { pub fn from_dir(root: &Path, closure: Option<&[String]>) -> io::Result<Tree>; pub fn from_tar(bytes: &[u8]) -> Result<Tree, BuildError>; pub fn to_tar(&self) -> Vec<u8> }` (tar is deterministic: sorted, zero mtimes).
  - `pub fn tree_hash(t: &Tree) -> [u8; 32]` (SHA-256 over sorted `path NUL len-le8 bytes`).
  - `pub struct BuildOutput { pub entry: String, pub chunks: Vec<(String, Vec<u8>)>, pub inputs: Vec<String> }` (`entry` is `agent.mjs`; chunk names `chunks/<name>-<hash>.mjs`, same shape as today's manifest; `inputs` = every tree file Rolldown read, for R2).
  - `pub fn build_agent(tree: &Tree) -> Result<BuildOutput, BuildError>`; `pub fn build_node_module(tree: &Tree, entry: &str, public_check: bool) -> Result<Vec<u8>, BuildError>` (platform Node, one ESM file, for the Node-side checks that use esbuild today); `pub fn derive_static(tree: &Tree) -> Result<StaticDerived, BuildError>` (`StaticDerived { tool_views: serde_json::Value, versions: Vec<String> /* pkg@ver of the stamped packages */ }`: each built-in directory's name equals its `package.json` `name` and it has a `version` (the `checkBuiltins` check), and `pidroid.toolViews` collected as `collectToolViews` did, minus catalog validation, which is Task 8a's smoke step); `build_agent` also runs the `publicBuiltins` import check (`checkPublicImports` port) and fails with its text; `pub enum BuildError { Missing{path,importer}, Resolve(String), Parse{file,line,col,msg}, Banned(String), Prelude(String), NotInApk(String), Other(String) }` (messages agent-readable).
  - `pub const ROLLDOWN_VERSION: &str = "1.5.0";`
  - CLI: `pidroid-bundle agent <runtime-js-dir> <out-dir>` (writes `agent.mjs`, chunks, `manifest.json` `{entry, chunks}`, `inputs.json`), `pidroid-bundle node <runtime-js-dir> <entry> <out.mjs> [--public]`.

- [ ] **Step 1: Write `build-config.json`** holding today's constants verbatim: `shims` (derived from `src/node-shims`, names `node:<n>` and `<n>`), `inject: ["src/node-shims/buffer-inject.ts"]`, `pidroidModules` (the three from `PIDROID_MODULES`), `publicBuiltins: ["web-fetch"]`, `banned` (`pi-mcp/dist/transports/stdio.js`, `cross-spawn`, `pi-mcp/dist/oauth/`), `required` (`pi-mcp/dist/client.js`, `pi-mcp/dist/transports/streamable-http.js`), `noSideEffects` (`pi-codemode/dist/runtime/(vm|prelude-source).js`), `preludeMarker: "(function (bridge,"`. Test `config_matches_build_plugin` (node script in `core/bundle/tests/`) asserts the JSON equals the constants still exported by `build-plugin.mjs` until Task 3 removes them.
- [ ] **Step 2: Failing tests** in `tests/plugins.rs` over tiny in-memory trees:
  - `pidroid_module_resolves_per_extension`: `src/builtins/a/index.ts` importing `pidroid:surface` builds, and the output contains the `bind("a")` instance; the same import from `src/x.ts` fails with a `BuildError` text containing `only a built-in extension`.
  - `unknown_pidroid_module_names_the_importer`: error text contains `unknown module pidroid:nope, imported from`.
  - `codemode_prelude_is_dropped`: a fixture package with `vm.js` that has a top-level side effect and no used export disappears from the output (`unused-codemode-prelude`); a use of its export keeps it and the build fails the prelude check with `contains the codemode prelude`.
  - `banned_input_fails`: an import reaching `pi-mcp/dist/oauth/x.js` with bytes in output fails with `holds pi-mcp's stdio or OAuth code`; a missing required file fails with `lacks pi-mcp's client`.
- [ ] **Step 3: Run** `cargo nextest run -p pidroid-bundle plugins`; expected FAIL (nothing implemented).
- [ ] **Step 4: Implement** `plugins.rs`: `struct PidroidModules` and `struct UnusedPrelude` as `rolldown_plugin::Plugin` impls (`resolve_id`, `load`; the prelude plugin returns `HookResolveIdOutput { side_effects: Some(HookSideEffects::False), .. }` after the inner resolve, as `build.mjs` does with esbuild's `sideEffects: false`). `checks.rs` runs after the build over the module graph (use the `module_parsed` hook or `BundleOutput`'s module list; whichever reports bytes-in-output) to port the banned/required/prelude checks.
- [ ] **Step 5: Failing build tests** in `tests/build.rs` using the real tree (`Tree::from_dir("../../runtime-js", None)`, skipped with a clear message if `node_modules` is absent, as the other host tests are):
  - `base_builds_and_has_the_manifest_shape`: `entry == "agent.mjs"`, every chunk matches `^chunks/[\w-]+-[A-Za-z0-9]{8}\.mjs$`, more than one chunk, no output contains the prelude marker.
  - `build_is_deterministic`: two builds of the same tree give byte-equal outputs; a build of a tree with one byte changed in `src/entry.ts` changes `entry` and `tree_hash`.
  - `missing_import_is_a_clean_error`: an edit adding `import "./nope.ts"` returns `BuildError::Missing` naming both files.
  - `syntax_error_is_located`: an edit with `const = ;` returns `Parse` with file, line, column.
  - `builtin_dir_and_package_name_must_agree` (the error names the directory), `public_builtin_importing_outside_the_map_fails` (a `web-fetch` fixture importing `node:fs`), `tool_views_collected_from_package_json`.
  - `npm_file_outside_closure`: with a `closure` list lacking a package file the edit imports, `NotInApk` names it (R2).
- [ ] **Step 6: Implement** `build_agent` with `BundlerOptions` mirroring `build.mjs`: `platform: Neutral`, `format: Esm`, main fields `module, main`, conditions `import, default`, `entry_filenames "agent"`, `chunk_filenames "chunks/[name]-[hash]"`, alias map from the config, the buffer inject, `.mjs` output extension, `code_splitting` on, over a `MemoryFileSystem` loaded from the tree (or the Task 1 fallback). Tree-shake `sideEffects` as upstream defines. The CLI is a thin wrapper.
- [ ] **Step 7: Run** `cargo nextest run -p pidroid-bundle`; expected PASS. Run `cargo deny --offline check bans sources advisories` and `cargo fmt --all --check`.
- [ ] **Step 8: Commit** `core/bundle core/Cargo.toml core/Cargo.lock core/deny.toml runtime-js/build-config.json`.

---

### Task 3: Node suite parity on Rolldown output, esbuild removed

**Files:**
- Modify: `runtime-js/build.mjs` (agent bundle and the Node-side checks call the `pidroid-bundle` CLI), `runtime-js/build-plugin.mjs` (keep `collectToolViews` and the checks' Node parts; drop esbuild plugins and constants, which now live in `build-config.json`), `runtime-js/package.json` (remove `esbuild`), `runtime-js/package-lock.json`, `scripts/test.sh` (build the CLI first), `core/runtime/build.rs` and `runtime-js/test/*.mjs` that import `build-plugin.mjs` (`pidroid-modules.test.mjs`, `bundle.test.mjs`, `gen-builtins.test.mjs`).
- Test: the whole `runtime-js/test/*.test.mjs` suite.

**Interfaces:**
- Consumes: Task 2 CLI (`pidroid-bundle agent`, `pidroid-bundle node`).
- Produces: `npm run build` still writes `dist/agent` (entry, chunks, `manifest.json`) and `dist/conformance.mjs`, plus the dev-time files; the CLI is the only bundler. Until Task 8a, `build.mjs` still writes the derived artifacts Rust embeds; 8a removes them from `dist/`.

- [ ] **Step 1: Baseline.** Run `npm test` on the current esbuild output and record pass counts in the commit message.
- [ ] **Step 2: Failing test** `runtime-js/test/rolldown-parity.test.mjs`: `agent_bundle_is_from_rolldown` (`dist/agent/manifest.json` exists and `dist/agent.meta.json` is gone), `esbuild_is_not_a_dependency` (`package.json` lists none, `node_modules/esbuild` absent after `npm ci`), `a2ui_catalog_checks_still_run` (build fails if a built-in's directory and extension names disagree: use a fixture dir).
- [ ] **Step 3: Port the build.** `build.mjs` runs `cargo run -p pidroid-bundle --release -- agent . dist/agent`; the conformance variant uses `pidroid-bundle node` with the stdin-style entry; `checkBuiltins` and `checkPublicImports` use `pidroid-bundle node` (`--public` checks the import map in Rust against `virtualSpecs` passed in the config); the a2ui catalog bundle uses `pidroid-bundle node`. Remove `unusedPrelude` and the esbuild imports. Delete `dist/agent.meta.json` handling: the banned/required checks now live in Task 2's `checks.rs`.
- [ ] **Step 4: Run the full `npm test`.** Expected: same pass count as Step 1 plus the new tests. A test that fails because of an esbuild-versus-Rolldown output difference (hash shape, export order, `import()` base names) is fixed in the test only if the behaviour under test is unchanged; otherwise fix the build config. List every such difference in the commit message (spec risk 2).
- [ ] **Step 5: Run** `npm run typecheck` and `npm run intl-audit`, then `cargo nextest run -p pidroid-runtime` (the engine tests that boot `dist/agent` must still pass on Rolldown output; this is the first end-to-end boot of Rolldown output).
- [ ] **Step 6: Commit** the modified paths by name.

---

### Task 4: The source tree in the APK (the base)

**Files:**
- Create: `core/pidroid-core/src/jsbuild/mod.rs`, `core/pidroid-core/src/jsbuild/source.rs`, `runtime-js/scripts/pack-source.mjs`.
- Modify: `core/pidroid-core/build.rs` (pack the base next to `resources.tar.gz`), `core/pidroid-core/src/resources.rs` (factor `install`/`unpack` to take the directory and stamp names so two archives share it), `core/pidroid-core/src/lib.rs`.
- Test: `core/pidroid-core/src/jsbuild/source.rs` (unit tests), `resources.rs` tests stay green.

**Interfaces:**
- Produces:
  - `pub static BASE_TGZ: &[u8]`, `pub const BASE_SHA256: &str` (build.rs).
  - `pub struct BaseManifest { pub files: BTreeMap<String, String /* sha256 hex */>, pub build_commit: String, pub interface_version: u32, pub rolldown: String, pub quickjs: String }` (`manifest.json` inside the archive).
  - `pub fn install_base(root: &Path) -> io::Result<BaseTree>` (unpacks into `<data>/js/base/` with the `.sha256` stamp, as `install_resources` does), `pub struct BaseTree { pub dir: PathBuf, pub manifest: BaseManifest }`, `impl BaseTree { pub fn load_tree(&self) -> io::Result<pidroid_bundle::Tree> }`.
  - `pub const JS_DATA_VERSION: u32 = 1;` stored in `<data>/js/version`; `pub fn open_js_dir(root: &Path) -> Result<PathBuf, JsDirError>` refuses another version with the text `PiDroid's JavaScript data is from an incompatible build. Delete the app's data directory and start again.` (data policy; no migration). Add the row to the format table in `datadir.rs`.

- [ ] **Step 1: Failing tests** (`source.rs`):
  - `base_archive_holds_src_and_closure_only`: every `manifest.files` path is under `src/` or `node_modules/`, none under `test/` or `dist/`, none is a `.map`, and the set equals the Task 2 `inputs` of a base build plus `build-config.json` and the consulted `package.json` files.
  - `base_installs_once_and_stamps`: second `install_base` returns the same dir without unpacking (stamp), and a stale stamp reinstalls (as `resources.rs::pack_then_install_round_trips`).
  - `manifest_hashes_match_files`: re-hash every installed file against `manifest.files`.
  - `older_js_data_is_refused`: `open_js_dir` on a dir whose `version` is 0 errors with the exact text above and writes nothing.
- [ ] **Step 2: Run** `cargo nextest run -p pidroid-core jsbuild::source`; expected FAIL.
- [ ] **Step 3: Implement.** `pack-source.mjs` (called from `build.mjs` after the agent build) writes `dist/base/` (the closure files from `inputs.json`, `manifest.json`) deterministically; `build.rs` packs it with the existing `resources_pack` helper, embeds `BASE_TGZ` and `BASE_SHA256`, and puts `build_commit` (`GIT_COMMIT`), `INTERFACE_VERSION`, `ROLLDOWN_VERSION` and the pinned rquickjs version in the manifest. Note `dist/agent` is no longer packed or embedded anywhere from here on (Task 9 removes the runtime's embed).
- [ ] **Step 4: Run** the focused tests and the existing `resources` tests; expected PASS.
- [ ] **Step 5: Commit** by path.

---

### Task 5: The converter's bundle op (Rolldown in the isolated process)

**Files:**
- Modify: `core/convert-wire/src/lib.rs` (`Op::Bundle { max_out: usize }`, code `4`, `encode_bundle`/`decode_bundle`), `core/convert/src/lib.rs` (`max_input`, `run`, `child_main` usage text and cut-input refusal), new `core/convert/src/bundle.rs`, `core/convert/Cargo.toml` (depend on `pidroid-bundle`), `core/pidroid-core/src/convert.rs` (client: `Converter::bundle`), the JNI/Kotlin `ConvertService` limits if the spike required them, `core/pidroid-core/src/jsbuild/mod.rs`.
- Test: `core/convert/tests/bundle.rs`, `core/pidroid-core/src/convert.rs` tests.

**Interfaces:**
- Consumes: `pidroid_bundle::{Tree, build_agent, BuildOutput, BuildError}`.
- Produces: `Converter::bundle(&self, tree_tar: &[u8], timeout: Duration) -> Result<BuildOutput, BundleError>` where `enum BundleError { Refused(String /* BuildError text */), Unavailable(String), Killed }` (`Killed`: signal or out of memory; retryable).

- [ ] **Step 1: Failing tests:**
  - `convert/tests/bundle.rs::bundle_op_round_trips`: `run(Op::Bundle{..}, tar)` of a tiny tree returns a wire-encoded output that `decode_bundle` turns into the same entry and chunks `build_agent` gives directly.
  - `bundle_op_refuses_a_cut_input`: the child refuses (exit 3) input over `max_input`, as `Transpile` does.
  - `bundle_error_text_survives`: a missing import's message comes back in `Refused`.
  - `convert.rs::bundle_killed_by_memory_cap_is_killed_not_refused`: with `with_memory(64 MiB)` the real-tree op ends `Killed`.
- [ ] **Step 2: Implement.** Limits for `Op::Bundle` (memory, CPU, input cap, output cap) from the Task 1 numbers, written as named constants with the measured values in the doc comment. The desktop child gets `RLIMIT_AS` like HTML. On Android the service process is already isolated; raise only what the spike showed necessary, for this op only.
- [ ] **Step 3: Run** `cargo nextest run -p pidroid-convert -p pidroid-core convert`; expected PASS. Check `scripts/release-check.sh`'s symbol greps still see rolldown only in the converter: add the positive and negative greps (debug vs release `libpidroid_core.so` must hold none of `rolldown`) and its test in `scripts/release-check-test.sh`.
- [ ] **Step 4: Commit** by path.

---

### Task 6: Interface version, with its pin test

**Files:**
- Create: `runtime-js/src/interface-version.ts` (`export const INTERFACE_VERSION = 1;`, plus the export `interfaceVersion()` from `entry.ts`), `core/pidroid-core/tests/interface_pin.rs`, `core/pidroid-core/tests/interface.pin` (the pinned hash).
- Modify: `core/runtime/src/bundle.rs` (`pub const INTERFACE_VERSION: u32 = 1;`, `BUNDLE_SHA256` removed from the comparisons), `core/runtime/src/wire.rs` (`RuntimeChild::Started { durable, interface: u32 }`), `core/runtime/src/child.rs`, `core/pidroid-core/src/runtime_child/remote.rs` (`check_started(durable: &str, interface: u32)`), `core/runtime/build.rs` (the digest embed goes with Task 9; keep until then).
- Test: `remote.rs` tests, `interface_pin.rs`, `runtime-js/test/interface.test.mjs`.

**Interfaces:**
- Produces: `pub const INTERFACE_VERSION: u32`; `check_started(durable, interface) -> Result<(), RuntimeError>` with the refusal text `the runtime child speaks interface {child}, but this core {INTERFACE_VERSION}; reinstall PiDroid`; the JS check: after the entry loads, `call("agent","interfaceVersion")` must equal `INTERFACE_VERSION` or the boot is refused with `this JavaScript speaks interface {n}, but PiDroid {m}` (this is what refuses an overlay).

- [ ] **Step 1: Failing tests:**
  - `check_started_accepts_matching_and_refuses_other` (in `remote.rs`): `(DURABLE_VERSION, INTERFACE_VERSION)` Ok; `(DURABLE_VERSION, INTERFACE_VERSION + 1)` Err with the text above; a wrong Durable version still errs.
  - `interface_pin::host_list_and_wire_types_are_pinned`: SHA-256 over (the sorted host function names the core passes in `Start.host`, from where `remote.rs:215` gets `names`) and (the normalized source of `RuntimeCore`, `RuntimeChild`, `WireModule`, `WireRuntimeError` from `core/runtime/src/wire.rs`: comments and whitespace stripped) equals the hex in `interface.pin`. On mismatch the failure message says: `the host-function list or a wire type changed: bump INTERFACE_VERSION in core/runtime/src/bundle.rs and runtime-js/src/interface-version.ts, then update interface.pin`.
  - `interface_pin::versions_agree`: parses `interface-version.ts` and asserts it equals the Rust constant.
  - `interface.test.mjs::interface_version_is_exported`.
- [ ] **Step 2: Implement** `INTERFACE_VERSION` in both languages, replace the bundle-hash check, write the pin. Confirm the pin test fails when a host name is added (do it once locally, revert).
- [ ] **Step 3: Run** `cargo nextest run -p pidroid-core remote interface_pin` and `npm test -- test/interface.test.mjs`; expected PASS.
- [ ] **Step 4: Commit** by path.

---

### Task 7: Core-supplied bytecode (compile in the child, load from bytes)

**Files:**
- Modify: `core/runtime/src/wire.rs` (`RuntimeCore::CompileBundle { id, bundled }` with the sources as the frame message; `RuntimeChild::CallReply` carries the bytecode as its message; `LoadBytecode` now carries the bytes as its frame message, `name` kept), `core/runtime/src/child.rs` (remove `own_bytecode`; compile and load handlers), `core/runtime/src/runtime/quickjs.rs` (`admit_bytecode` replaced by `check_bytecode_header`; compile function from `build.rs::compile_module`), `core/runtime/src/runtime/mod.rs` (`AgentRuntime::compile_bundle`, `load_bytecode(name, &[u8], trust)` now takes owned/leaked bytes, QuickJS keeps pointing into them), `core/pidroid-core/src/runtime_child/remote.rs`, `core/runtime/src/runtime/sandbox.rs`.
- Test: `core/runtime/src/runtime/quickjs.rs` tests, `core/pidroid-core/src/runtime_child/remote.rs` tests, `core/runtime/tests/compile.rs`.

**Interfaces:**
- Consumes: Task 2's `BuildOutput` (shared test build, see Step 1).
- Produces:
  - `AgentRuntime::compile_bundle(&self, entry: &str, modules: &[(String, String)]) -> Result<Vec<(String, Vec<u8>)>, RuntimeError>` (name to bytecode, entry named `agent`, chunks under their manifest names; same flags as `build.rs`: little-endian, `strip_source: true`, `strip_debug: false`, one fresh `Runtime` per module with a `BuiltinResolver`/`BuiltinLoader` over the sources).
  - `AgentRuntime::load_bytecode(&self, name: &str, bytecode: Vec<u8>, trust: Trust)`: the bytes are leaked into a `'static` buffer owned by the runtime for its lifetime (QuickJS points into them), and freed when the child exits.
  - A test helper `jsbuild::test_support::base_build() -> &'static BuildOutput` and `base_bytecode()` memoized once per test process (spec call 3: Rust tests share one cached build per run).

- [ ] **Step 1: Failing tests:**
  - `compile.rs::compiled_modules_load_and_boot`: compile the shared base build, load the entry and chunks via `load_bytecode`, and call `interfaceVersion` (Task 6) on the booted entry.
  - `load_bytecode_rejects_garbage`: random bytes, bytes with a wrong `BC_VERSION` byte, an empty slice, and a truncated real module each return `RuntimeError::Js`, never abort the child (`check_bytecode_header`: version byte, minimum length; deeper verification is not possible, QuickJS does not verify).
  - `bytecode_loads_only_under_the_name_compiled_in`: loading an entry's bytes as `"chunks/x.mjs"` errors with the name mismatch text (QuickJS registers the compiled-in name).
  - `remote.rs::compile_then_load_through_the_pipe`: through `RemoteFactory`, `compile_bundle` returns bytes, `load_bytecode` of them boots, `check_started` passes.
  - `child_survives_a_corrupt_load`: a corrupt load answers an error and the child still serves a following good load (the child is untrusted but the core's boot must see an error, not a hang).
- [ ] **Step 2: Implement** per the Interfaces. The size of a frame for the whole bundle (about 7 MB sources in, about 9 MB bytecode out) stays within the wire's frame cap or the cap is raised with a named constant `MAX_COMPILE_FRAME_BYTES`; add the test `compile_frame_cap_fits_the_base`.
- [ ] **Step 3: Run** `cargo nextest run -p pidroid-runtime -p pidroid-core compile bytecode remote`; expected PASS.
- [ ] **Step 4: Commit** by path.

---

### Task 8: The build pipeline and the bytecode cache (boot from source)

**Files:**
- Create: `core/pidroid-core/src/jsbuild/cache.rs`, `core/pidroid-core/src/jsbuild/pipeline.rs`.
- Modify: `core/pidroid-core/src/jsbuild/mod.rs`, `core/pidroid-core/src/agent.rs` (`rebuild`/boot at 3425-3500: the entry now comes from the pipeline; `AgentChunks` serves the pipeline's chunk names instead of `BUNDLE_CHUNK_NAMES`), `core/pidroid-core/src/ui/api` (a `js_build_status` stream: `Idle | Building{phase} | Failed{message, retryable}`), `ui/lib/home/` (first-build progress screen), `core/runtime/src/bundle.rs`/`build.rs` (embedded bytecode removed: Task 9 does the rest of the cleanup).
- Test: `cache.rs` and `pipeline.rs` unit tests, a Flutter widget test for the progress screen.

**Interfaces:**
- Consumes: Tasks 2, 4, 5, 7.
- Produces:
  - `pub struct CacheKey { pub tree_hash: [u8;32], pub rolldown: String, pub quickjs: String, pub interface: u32 }` with `fn dir_name(&self) -> String`.
  - `pub struct BytecodeCache { .. }`: `open(root: &Path) -> io::Result<Self>`, `get(&self, &CacheKey) -> Option<CachedBuild>`, `put(&self, &CacheKey, &CachedBuild) -> io::Result<()>`, `evict(&self, keep: &[CacheKey])`; `pub struct CachedBuild { pub entry: Vec<u8>, pub chunks: Vec<(String, Vec<u8>)> }`. Layout `<data>/js/cache/<key>/{index.json, entry.qbc, chunks/*.qbc}`; `index.json` holds each file's SHA-256, verified on `get` (a mismatch deletes the entry and misses). Eviction keeps the current and previous builds. Written atomically (tmp dir then rename, then directory sync, as `resources.rs`).
  - `pub async fn load_effective(env: &PipelineEnv, tree: &Tree, progress: impl Fn(Phase)) -> Result<Loaded, PipelineError>` where `Loaded { entry: Vec<u8>, chunks: Vec<(String, Vec<u8>)>, key: CacheKey }`, `enum Phase { Checking, Bundling, Compiling }`, `enum PipelineError { Build(String), Compile(String), ConverterKilled, Disk(String) }` (`ConverterKilled` and `Disk` are retryable).
  - `QuickJS version` is `rquickjs`'s pinned version string from `BaseManifest.quickjs`.

- [ ] **Step 1: Failing tests (`cache.rs`):** `key_differs_when_any_part_differs` (four variants), `put_get_round_trips`, `corrupt_file_is_a_miss_and_is_deleted`, `interrupted_put_leaves_no_entry` (a `.tmp` dir with no rename is ignored and swept), `evict_keeps_current_and_previous`, `older_cache_layout_is_refused` (the cache has `version`; a different one yields the Task 4 data-policy error text).
- [ ] **Step 2: Failing tests (`pipeline.rs`):** `cold_build_then_hit` (first call builds through the shared test build and compiles; a second call returns without calling the converter: a counting fake `Converter`), `edit_changes_the_key`, `build_error_surfaces_agent_readable_text`, `converter_killed_is_retryable_and_leaves_no_cache_entry`, `disk_full_is_retryable` (inject an `io::Error` from `put`), `progress_phases_arrive_in_order`.
- [ ] **Step 3: Implement** the cache and pipeline. In `agent.rs`'s boot, a failure to build or compile the **base** yields `AgentError` with the retry text (not a crash loop: the agent stays up in a "cannot start" state that `js_build_status` reports `Failed{retryable}`; a `retry_js_build()` call re-enters the pipeline). Remove `BUNDLE_BYTECODE`, `BUNDLE_CHUNKS`, `ENTRY_BYTECODE`, `chunk_bytecode`, `debug_boot_from_source` and the `BUNDLE` embed in this task (the whole boot now goes through the pipeline; tests use `test_support::base_build`). Update every caller the compiler finds.
- [ ] **Step 4: Progress screen.** Dart widget `FirstBuildScreen` shows the phase text (`Preparing PiDroid for this phone: bundling…`/`compiling…`), and on `Failed{retryable}` a Retry button and the message; a widget test `first_build_screen_shows_phase_and_retry`. It shows only when `js_build_status` is not `Idle` for over 300 ms (a cache hit never flashes it).
- [ ] **Step 5: Run** `cargo nextest run -p pidroid-core jsbuild agent` (the agent tests now boot through the pipeline: the first run builds the base once), `flutter test test/home/first_build_screen_test.dart`; expected PASS.
- [ ] **Step 6: Commit** by path.

---

### Task 8a: Derived artifacts from the build (registry, import map, tool views, skills; catalog guard) (R1)

**Files:**
- Create: `core/pidroid-core/src/jsbuild/derived.rs`, `runtime-js/src/derived.ts`.
- Modify: `runtime-js/src/entry.ts` (export `describeDerived`), `runtime-js/src/builtins/skills/index.ts` (no `dist/skills.json` import: reads the boot value), `runtime-js/build.mjs` and `build-plugin.mjs` (no longer write or compute `builtins.json`, `import-map.json`, `tool-views.json`, `skills.json`, `dist/resources/skills`; the A2UI catalog JSON files and `codemode-prelude.js` stay), `runtime-js/build-config.json` (`otherExtensions`), `core/pidroid-core/src/ext/mod.rs` (`BUILTIN_EXTENSIONS`, `builtin_extensions()`, `is_reserved_name` read the registry), `core/pidroid-core/src/ext/loader.rs` (`IMPORT_MAP`, `api_stamp()`), `core/pidroid-core/src/ui/` tool-views loading, `core/pidroid-core/src/jsbuild/cache.rs` (the cache entry holds `derived.json`), `core/pidroid-core/src/resources.rs` and `runtime-js/scripts/resources.mjs` (`skills/` leaves the archive), `core/pidroid-core/build.rs`.
- Test: `derived.rs` tests, `runtime-js/test/derived.test.mjs`, the existing `registry_names_are_reserved`, `tool_views.rs` and `extensions.test.mjs` tests, adapted.

**Interfaces:**
- Consumes: Task 2 `derive_static`, Task 8 cache and pipeline.
- Produces:
  - JS `describeDerived(): { builtins: Record<string, string[]>; importMap: { virtual: Record<string,string[]>; test: Record<string,string[]>; pidroid: Record<string,string[]> }; skills: { name: string; description: string; files: Record<string,string> }[]; catalogs: { basic: string; charts: string } /* SHA-256 hex of the canonical JSON */ }`. Pure: no host calls, so a host runtime can evaluate it (Task 9 prefill).
  - `pub struct Derived { pub builtins: BTreeMap<String, Vec<String>>, pub import_map: ImportMap, pub api_stamp: String, pub tool_views: serde_json::Value, pub skills: Vec<SkillFiles> }` with `Derived::compute(js: JsDerived, stat: StaticDerived) -> Result<Derived, DerivedError>`; stored in the cache entry as `derived.json` (covered by the entry's hash check).
  - `pub struct DerivedRegistry` (`Arc<RwLock<Arc<Derived>>>`): `current() -> Arc<Derived>`, `set(Arc<Derived>)`; set before extensions load on every boot, from the cache entry on a hit.
  - `pub fn check_catalogs(js: &JsDerived) -> Result<(), String>` against the embedded `a2ui-catalog.json` and `a2ui-charts-catalog.json` digests, failing with the catalog text in R1.

- [ ] **Step 1: Failing tests (JS):** `describe_derived_lists_every_builtin_and_its_tools` (equals what `checkBuiltins` produced, kept as a fixture until removed); `describe_derived_import_map_matches_node_exports` (the old `extensions.test.mjs` equality, now between `describeDerived().importMap` and Node's namespaces of the same packages); `describe_derived_is_pure` (runs with no host installed); `skills_come_from_the_boot_value`.
- [ ] **Step 2: Failing tests (Rust):** `registry_follows_the_build` (a derived with a new built-in tool makes `is_reserved_name` and `builtin_extensions()` see it); `import_map_and_stamp_follow_the_build` (a changed export list changes `api_stamp()`, which is what invalidates installed extensions' passed-tests stamp, as before); `tool_view_checks_run_on_derived` (a view with an unknown icon fails `Derived::compute`); `catalog_change_is_refused` (a changed digest returns the exact text above); `catalog_unchanged_passes`; `derived_json_is_in_the_cache_hash`; `skills_installed_atomically_and_stamped_by_key`; `registry_names_are_reserved_against_the_booted_registry` (the old test, now against the cache build).
- [ ] **Step 3: Implement.** Move the four artifact computations as the R1 list says; `Derived::compute` is the only reader of `describeDerived` output. `pipeline::load_effective` returns `derived` in `Loaded`; the agent boot sets the registry before `load_extensions`. Delete the `include_str!`s and their `build.rs` embeds.
- [ ] **Step 4: Run** `npm test -- test/derived.test.mjs test/extensions.test.mjs test/tool-views.test.mjs test/skills.test.mjs`, `cargo nextest run -p pidroid-core jsbuild::derived ext tool_views skills resources`; expected PASS.
- [ ] **Step 5: Commit** by path.

---

### Task 9: Prefilled cache at APK build time, and the embed cleanup

**Files:**
- Modify: `core/bundle/src/bin/pidroid-bundle.rs` (`prefill` subcommand), `core/runtime/build.rs` (strip down to `DURABLE_VERSION` and the interface constant; no bytecode compile, no `rquickjs` build dependency), `core/runtime/src/bundle.rs`, `core/pidroid-core/build.rs`, `scripts/build-android-libs.sh` (run `pidroid-bundle prefill` on the host; no `npm run build` dependency for the bundle), the Gradle tasks if they call the JS build, `core/pidroid-core/src/jsbuild/source.rs`, `scripts/release-check.sh`.
- Test: `core/pidroid-core/src/jsbuild/source.rs`, `core/bundle/tests/prefill.rs`, `scripts/release-check-test.sh`.

**Interfaces:**
- Produces: `pidroid-bundle prefill <runtime-js-dir> <out-dir>` writes `base-cache/` laid out exactly as `BytecodeCache` (same `CacheKey`, same `index.json`); it also evaluates `describeDerived()` in a host QuickJS runtime and writes `derived.json` (Task 8a), and runs the same `build_agent` and the same QuickJS compile (`rquickjs =0.14.0`, same options as Task 7) on the host. `install_base` also seeds `<data>/js/cache/<key>` from the archive's `base-cache/` when absent. The prefill's `CacheKey` is by construction the one the phone computes for the APK's own base tree.

- [ ] **Step 1: Failing tests:**
  - `prefill.rs::prefill_equals_a_phone_build`: build the base through `pipeline::load_effective` (phone path, via the runtime child compile) and through `prefill`; assert the same `CacheKey`, byte-equal bytecode and equal `derived.json`. (If QuickJS host and child compile ever differ, this is the test that finds it.)
  - `source.rs::prefilled_entry_is_seeded_and_hit`: after `install_base` on an empty data dir, `load_effective` of the unmodified base makes zero converter calls.
  - `release_check`: the APK must contain `base.tar.gz` and must not contain a precompiled `agent.qbc` or a `chunks/*.qbc` outside the archive's `base-cache/`; the positive control is the debug APK.
- [ ] **Step 2: Implement** prefill and wire it into `build-android-libs.sh` before the cargo steps; delete the now-dead bytecode embed in `core/runtime/build.rs`. Keep the existing `test.sh` Android library check for the prelude: it now greps `base-cache/` and the archive.
- [ ] **Step 3: Run** `cargo nextest run -p pidroid-bundle prefill -p pidroid-core jsbuild`, `scripts/release-check-test.sh`; expected PASS. Build the debug APK once (`scripts/build-android-libs.sh`) and record APK size next to Task 1's estimate.
- [ ] **Step 4: Commit** by path.

---

### Task 10: The overlay store and generations

**Files:**
- Create: `core/pidroid-core/src/jsbuild/overlay.rs`, `core/pidroid-core/src/jsbuild/generations.rs`.
- Modify: `core/pidroid-core/src/jsbuild/mod.rs`, `core/pidroid-core/src/datadir.rs` (format table row).
- Test: both files' unit tests.

**Interfaces:**
- Consumes: `BaseManifest` (Task 4), `Tree`, `tree_hash`.
- Produces:
  - `pub enum OverlayEntry { Edited { bytes: Vec<u8>, base_hash: String }, New { bytes: Vec<u8> }, Deleted { base_hash: String } }`.
  - `pub struct Overlay { pub files: BTreeMap<String, OverlayEntry> }`, `impl Overlay { pub fn apply(&self, base: &Tree) -> Result<Tree, OverlayError>; pub fn digest(&self) -> [u8;32]; pub fn validate(&self, base: &BaseManifest) -> Result<(), OverlayError> }` (`validate`: paths under `src/` only, no `..`, a `base_hash` equals the base manifest's, at most 128 files, 512 KiB each, 4 MiB total, the file types of `snapshot.rs` rules plus `.d.ts`).
  - `pub struct GenerationStore { .. }`: `open(root: &Path) -> Result<Self, JsDirError>`, `install(&self, overlay: &Overlay, meta: GenMeta) -> io::Result<u64>`, `active(&self) -> Option<(u64, Overlay, GenMeta)>`, `list(&self) -> Vec<GenSummary>`, `activate(&self, id: Option<u64>) -> io::Result<()>` (`None` = base only), `park(&self, id: u64, reason: &str)`. `GenMeta { base_commit: String, interface: u32, created_ms: u64, smoke: SmokeResults, snapshot_digest: String }`. Layout `<data>/js/overlay/<id>/{files/, meta.json}` and `<data>/js/overlay/active` (a file holding the id, replaced atomically; absent = base only). Install is: write generation dir, sync it, then flip `active` last.

- [ ] **Step 1: Failing tests:** `apply_replaces_adds_and_deletes`; `apply_refuses_a_stale_base_hash`; `validate_rejects_paths_outside_src` (`node_modules/x`, `../x`, `/abs`, `src/../../x`); `validate_enforces_size_caps`; `digest_is_stable_and_order_independent`; `install_flips_active_last` (crash simulated by a fault hook after writing the dir and before the flip leaves `active` on the old id, and the orphan dir is swept at `open`); `activate_none_means_base_only`; `list_keeps_all_generations_and_marks_parked`; `older_overlay_layout_is_refused` (version file mismatch, Task 4's text).
- [ ] **Step 2: Run** `cargo nextest run -p pidroid-core jsbuild::overlay jsbuild::generations`; expected FAIL, then implement; expected PASS.
- [ ] **Step 3: Commit** by path.

---

### Task 11: The `edit_source` and `propose_source_change` tools

**Files:**
- Create: `runtime-js/src/builtins/source-edit/{index.ts,package.json}`, `core/pidroid-core/src/jsbuild/proposal.rs`.
- Modify: `runtime-js/src/builtins/install.ts` (register), `runtime-js/src/harness-adapter.ts` if it statically imports the list, `runtime-js/dist/builtins.json` regenerated by the build, `core/pidroid-core/src/ext/proposal.rs` (reuse `edit_host_fn` shape; do not copy: factor the shared drafts code if clean), the host function table (`ext_edit`-style `source_edit`, `source_propose`), `core/pidroid-core/src/jsbuild/mod.rs`.
- Test: `runtime-js/test/source-edit.test.mjs`, `proposal.rs` unit tests.

**Interfaces:**
- Consumes: Task 10 `Overlay`, the effective tree.
- Produces:
  - JS tool `edit_source({ path: string })`: copies the effective-tree file `src/<path>` into `/workspace/src-drafts/<path>` (creating directories), returns `{ draft: string, base_hash: string, from: "base" | "overlay" }`; `path` may name a new file (creates an empty draft, `base_hash: "new"`); refuses anything outside `src/`.
  - JS tool `propose_source_change({ description: string })`: reads every file under `/workspace/src-drafts` (compared with the effective tree, unchanged files ignored; a draft file replaced by an empty file named `.deleted` marks a deletion) and calls the host.
  - Rust `pub fn snapshot_drafts(vfs: &Vfs, effective: &Tree, base: &BaseManifest) -> Result<DraftSet, String>` where `DraftSet { overlay: Overlay, digest: [u8;32] }` (reads from disk once and pins the digest; the candidate build and the card and the install all use this snapshot, never the live drafts).
  - Proposer id check as in `ext/proposal.rs:491`: only `source-edit` may call these host functions (`BadHandle` otherwise).

- [ ] **Step 1: Failing tests:** `edit_source_copies_the_effective_file` (an overlay-edited file is copied from the overlay, `from: "overlay"`); `edit_source_refuses_node_modules_and_traversal`; `edit_source_new_file`; `snapshot_ignores_unchanged_drafts`; `snapshot_pins_the_digest_against_a_later_edit` (changing a draft after the snapshot does not change `DraftSet.overlay`); `snapshot_caps_enforced` with the Task 10 caps; `only_source_edit_may_call_the_host_fns`; `propose_without_changes_says_so` ("no draft differs from the current source").
- [ ] **Step 2: Implement.** The tools' JS descriptions say what the agent needs: edits are TypeScript, the whole of `runtime-js/src` is editable, `package.json` files of built-ins are editable but `name` must equal the directory (R1 refusals come at the card step). Register `source-edit` as an additional built-in name (this is an APK change, fine: `builtins.json` is regenerated).
- [ ] **Step 3: Run** `npm test -- test/source-edit.test.mjs test/gen-builtins.test.mjs`, `cargo nextest run -p pidroid-core jsbuild::proposal` plus the Rust `registry_names_are_reserved` test; expected PASS.
- [ ] **Step 4: Commit** by path.

---

### Task 12: The candidate build and the smoke suite (milestone: candidate pipeline)

**Files:**
- Create: `runtime-js/src/smoke.ts`, `core/pidroid-core/src/jsbuild/candidate.rs`.
- Modify: `runtime-js/src/entry.ts` (`runSmoke`, `describeDerived` exports (Task 8a)), `core/pidroid-core/src/ext/loader.rs` or the sandbox runtime factory (a candidate sandbox runtime child: `ExtModules::sandbox()` shape, no real egress, no data dir, the faux provider), `core/pidroid-core/src/jsbuild/mod.rs`.
- Test: `runtime-js/test/smoke.test.mjs`, `candidate.rs` tests.

**Interfaces:**
- Consumes: Tasks 7, 8, 10, 11.
- Produces:
  - `pub async fn evaluate_candidate(env: &CandidateEnv, draft: &DraftSet, effective: &Tree) -> CandidateReport` where `CandidateReport { pub build: Result<(), String>, pub smoke: Vec<SmokeStep>, pub catalog_refusal: Option<String>, pub derived: Option<Derived>, pub passed: bool }`, `SmokeStep { name: &'static str, ok: bool, detail: String }` with the fixed steps `boot`, `turn`, `tool_call`, `a2ui_render`, and one `host_<group>` per host-function group (the groups from Task 6's host list; one cheap call each, answered by the sandbox's recording host).
  - JS `runSmoke(host): Promise<SmokeStep[]>` (R6): boots the harness with pi-ai's faux provider scripted to answer one text turn, then call a built-in tool, then emit one A2UI surface and check the renderer-side `validatePayload` accepts it.
  - The candidate's booted `describeDerived()` (Task 8a) yields the candidate's `Derived` (kept for install, so the new registry follows the new build); `check_catalogs` failing sets `catalog_refusal` and `passed = false`. The smoke suite adds steps `tool_views` (each built-in's views validated against the catalog with `validatePayload`) and `builtin_names` (each built-in directory's extension name equals the directory).

- [ ] **Step 1: Failing tests:**
  - `unmodified_base_passes_every_step` (the shared base build, all steps ok, `catalog_refusal` is `None`).
  - `syntax_error_never_reaches_smoke` (`build` is `Err` with the located text; `smoke` empty).
  - `module_throwing_at_load_fails_boot_step`.
  - `import_cycle_with_tla_hang_times_out` (a module awaiting forever fails `boot` within the boot timeout, the sandbox child is killed).
  - `tool_call_breakage_is_found`: an edit making `fs-tools` throw fails `tool_call`.
  - `renaming_a_builtin_directory_fails_builtin_names`.
  - `adding_a_tool_to_a_builtin_builds_passes_smoke_and_is_listed` (the proof test, R1): an overlay adding a tool to `fs-search` passes every step, `derived` lists the new tool, and a faux-provider turn calls it and gets its result in the sandbox.
  - `a_bad_tool_view_fails_the_tool_views_step`.
  - `editing_a_skill_text_changes_derived_skills`.
  - `a_catalog_edit_is_refused_with_the_plain_text`: `catalog_refusal` is the R1 text and `passed` is false.
  - `a_host_group_call_that_throws_fails_that_step`.
  - `smoke.test.mjs::smoke_passes_in_node_with_a_fake_host` (the JS half, using `fake-host.mjs`).
- [ ] **Step 2: Implement.** The candidate runtime uses a boot timeout from `BOOT_TIMEOUT`; the pipeline's cache is **not** written for a candidate (only on install). Build, compile and smoke run in that order and stop at the first failure (spec: only a passing candidate reaches the card).
- [ ] **Step 3: Run** `npm test -- test/smoke.test.mjs`, `cargo nextest run -p pidroid-core jsbuild::candidate`; expected PASS.
- [ ] **Step 4: Milestone run (CLAUDE.md cadence):** `scripts/test.sh` once with the Flutter and Android PATH from Global Constraints, to catch breakage from Tasks 2-12 early. Fix and commit separately if anything fails.
- [ ] **Step 5: Commit** by path.

---

### Task 13: The source-change card

**Files:**
- Create: `ui/lib/trusted/source_card.dart`, `core/pidroid-core/src/jsbuild/card.rs`.
- Modify: `core/pidroid-core/src/ui/api/types.rs` (`UiSourceProposal`), `core/pidroid-core/src/ui/api/mod.rs` (`answer_source_proposal(id, install)`), `ui/lib/inbox/` (render the card where `ExtensionCard` renders), the flutter_rust_bridge generated files (`flutter_rust_bridge_codegen generate`, per the repo's usual step), `core/pidroid-core/src/ui/inbox.rs`.
- Test: `ui/test/trusted/source_card_test.dart`, `card.rs` tests.

**Interfaces:**
- Consumes: `CandidateReport`, `DraftSet`, `ext::proposal`'s diff cutting (`MAX_DIFF_LINES`, `MAX_DIFF_LINE_CHARS`, `MAX_DIFF_BYTES`).
- Produces: `pub struct SourceCard { id, description, files: Vec<CardFile { path, bytes, base_hash12: String, status: Edited|New|Deleted }>, diff: Vec<DiffLine>, truncated: usize, build_ok: bool, smoke: Vec<SmokeStep>, applies_when_idle: bool (always true), from_commit: String }` built by `pub fn card(draft: &DraftSet, effective: &Tree, report: &CandidateReport, commit: &str) -> SourceCard`; Dart `SourceCard` widget with the same cut rules as `ExtensionCard` (W14: the `CutInstall` mixin: "Install without seeing N lines", two taps), armed buttons and the overlay shield, the line "Applies when the agent is idle", the smoke results as a list, and "Edited from <12 hex> (APK <commit12>)" per file. No fingerprint (spec decision 5). Rust builds every field; the agent's description and paths are shown as untrusted plain text.

- [ ] **Step 1: Failing Rust tests:** `card_diff_cuts_like_the_extension_card` (a 5,000 line diff reports `truncated`), `card_never_built_for_a_failed_candidate` (`card()` returns `Err` unless `report.passed`), `card_lists_base_hash_per_file`, `card_for_a_deleted_file`.
- [ ] **Step 2: Failing Dart tests:** `source_card_shows_files_smoke_and_idle_line`, `cut_diff_needs_two_taps` (reuses the existing `CutInstall` expectations), `install_sends_one_answer_on_double_tap`, `reject_answers_false`.
- [ ] **Step 3: Implement** the Rust card and API, regenerate bindings, write the Dart widget (reuse `CutInstall`, `ArmedButtons`, `CardShield`, `TrustedFrame` from `extension_card.dart`; do not copy their code).
- [ ] **Step 4: Run** `cargo nextest run -p pidroid-core jsbuild::card`, `flutter test test/trusted/source_card_test.dart`, and the existing `extension_card_test.dart`; expected PASS.
- [ ] **Step 5: Commit** by path.

---

### Task 14: Install at idle, restart, and rollback

**Files:**
- Create: `core/pidroid-core/src/jsbuild/install.rs`, `ui/lib/settings/source_page.dart`.
- Modify: `core/pidroid-core/src/agent.rs` (`when_idle`, R7; a boot that reads the active generation), `core/pidroid-core/src/ui/api/mod.rs` (`js_generations()`, `set_js_generation(id: Option<u64>)`), `ui/lib/settings/settings_page.dart` (a row "PiDroid's own code").
- Test: `install.rs` tests, `ui/test/settings/source_page_test.dart`.

**Interfaces:**
- Consumes: Tasks 8, 10, 12, 13.
- Produces: `pub async fn install_snapshot(env: &InstallEnv, proposal_id: &str) -> Result<u64, InstallError>` (installs exactly the `DraftSet` the card showed: re-checks its digest against the pinned one, `GenerationStore::install`, then `agent.when_idle().await`, then `restart`; the cache for the new key is written by the first boot of it, or by `evaluate_candidate`'s compile output if kept: builder's choice, tested either way by `second_boot_is_a_cache_hit`). Rollback: `set_js_generation(None)` is "base only"; Settings lists every generation (id, time, description, parked reason) with one tap to activate; rollback also waits for idle.

- [ ] **Step 1: Failing tests:** `install_installs_the_shown_snapshot` (draft edited after the card is shown, installed generation still equals the card's digest); `install_waits_for_idle` (a turn running: no restart until it ends, the turn completes; Durable's resumed task survives the restart: assert a persisted task resumes after, using the existing restart tests' harness); `install_after_idle_restarts_on_the_new_build`; `crash_between_generation_write_and_restart_boots_the_new_generation_once` (fault hook); `rollback_to_base_only_boots_the_base`; `rollback_to_an_older_generation_activates_it`; `rollback_is_reachable_with_the_agent_down` (the API works when the runtime is not up); Dart `source_page_lists_generations_and_rolls_back`; and the end-to-end proof of R1, `overlay_adds_a_tool_to_a_builtin_end_to_end`: drive `edit_source` and `propose_source_change` through the faux provider, approve the card, wait for idle and the restart, and assert `is_reserved_name` knows the new tool, its tool view shows, and a following faux-provider turn calls the tool and returns its result; rolling back to base only removes the tool again.
- [ ] **Step 2: Implement** and **run** `cargo nextest run -p pidroid-core jsbuild::install agent`, `flutter test test/settings/source_page_test.dart`; expected PASS.
- [ ] **Step 3: Commit** by path.

---

### Task 15: Boot watchdog

**Files:**
- Create: `core/pidroid-core/src/jsbuild/watchdog.rs`.
- Modify: `core/pidroid-core/src/agent.rs` (boot path), `core/pidroid-core/src/ui/inbox.rs` (a notice kind), `core/pidroid-core/src/jsbuild/generations.rs` (`park`).
- Test: `watchdog.rs` tests, an agent test.

**Interfaces:**
- Produces: `pub struct BootWatchdog { .. }` with `fn record_start(&self, gen: u64)`, `fn record_ok(&self, gen: u64)` (called once the boot's `HOST_CHECK` and a first `call` succeed), `fn should_boot_base(&self) -> Option<ParkReason>`; state in `<data>/js/overlay/boot.json` (a start counter per generation, written before the boot begins so a crash counts). Two consecutive failed or crashed boots of an overlay generation: boot the base, `park` that generation, and file an Inbox item `Your PiDroid code edit (generation N) kept the app from starting, so PiDroid is running the original code. You can look at it in Settings.`

- [ ] **Step 1: Failing tests:** `one_failed_boot_does_not_park`; `two_failed_boots_park_and_boot_the_base`; `a_crash_counts_as_a_failed_boot` (a start recorded with no ok, then a new process); `a_good_boot_resets_the_count`; `parked_generation_is_not_reactivated_on_restart`; `base_only_boots_are_never_counted`; `watchdog_state_survives_power_loss_mid_write` (atomic replace); agent test `looping_module_overlay_ends_on_the_base_with_an_inbox_item` (an overlay whose entry loops forever, driven through `Settings` with a short boot timeout).
- [ ] **Step 2: Implement; run** `cargo nextest run -p pidroid-core jsbuild::watchdog`; expected PASS.
- [ ] **Step 3: Commit** by path.

---

### Task 16: APK-update reconciliation

**Files:**
- Create: `core/pidroid-core/src/jsbuild/reconcile.rs`.
- Modify: `core/pidroid-core/src/agent.rs` (run at first start after `install_base` reports it unpacked a new base), `core/pidroid-core/src/ui/inbox.rs`, `runtime-js/src/builtins/source-edit/index.ts` (tool text for re-applying parked edits).
- Test: `reconcile.rs` tests.

**Interfaces:**
- Consumes: Tasks 4, 8, 10, 12, 15.
- Produces: `pub async fn reconcile(env: &ReconcileEnv, old: &GenMeta, overlay: &Overlay, new_base: &BaseTree) -> Reconciled` where `Reconciled { kept: Overlay, dropped: Vec<String>, parked: Vec<ParkedFile>, outcome: Applied | WholeParked(String) }`. Rules (spec C): base hash unchanged: keep; the new base file equals the overlay file: drop (upstreamed); otherwise park. The per-file result is a **candidate tree** that is built, compiled and smoke-tested (`evaluate_candidate`) before it boots; if that fails, the **whole overlay** is parked (spec call 2). An interface-version change parks every file without evaluating. A kept file re-stamps `base_commit` (R8). Parked content stays readable under `/workspace/src-parked/` and one Inbox item names the files and says the agent can re-apply them; the agent's re-application goes through Task 11-14 as a normal proposal.

- [ ] **Step 1: Failing tests:** `unchanged_base_keeps`; `identical_to_new_base_drops`; `changed_base_parks`; `deleted_file_with_changed_base_parks`; `new_file_that_now_exists_in_the_base_parks`; `mixed_overlay_is_evaluated_as_a_whole` (per-file rules pass but the combined tree fails smoke: whole overlay parked, no part boots); `interface_change_parks_everything_without_a_build`; `nothing_parked_files_no_inbox_item`; `reconcile_is_idempotent_if_interrupted` (a crash after writing the new generation and before flipping `active` re-runs cleanly).
- [ ] **Step 2: Implement; run** `cargo nextest run -p pidroid-core jsbuild::reconcile`; expected PASS.
- [ ] **Step 3: Commit** by path.

---

### Task 17: The `github` built-in and the token field

**Files:**
- Create: `runtime-js/src/builtins/github/{index.ts,package.json}`, `core/pidroid-core/src/jsbuild/export_overlay.rs`.
- Modify: host function table (`js_overlay_export`), `core/pidroid-core/src/secrets/presets.rs` or the egress binding registration (a `github` binding: origin `https://api.github.com`, header `authorization`, prefix `Bearer `, name `github-token`), `core/pidroid-core/src/ui/api/mod.rs` (`set_github_token(token: String)`, `has_github_token()`), `ui/lib/settings/secrets_page.dart` (token field beside the key fields), `runtime-js/dist/builtins.json` regeneration, `ui/test/settings/secrets_page_test.dart`.
- Test: `runtime-js/test/github.test.mjs`, `export_overlay.rs` tests, Dart test.

**Interfaces:**
- Produces:
  - JS tool `open_pull_request({ title: string, body?: string })`: calls host `js_overlay_export()` returning `{ generation, baseCommit, buildCommit, files: [{ path, content (base64) | null /* deleted */ }], smoke: SmokeStep[] }`, refuses (`unknown`, `-dirty`, not an ancestor of `main`, R8; no overlay; no token), then through `fetch` to `https://api.github.com` (the sealed token injected by egress; JS never sees it): `GET /repos/garyp/pidroid/compare/<commit>...main`, `POST /git/blobs` per file, `POST /git/trees` with `base_tree` = the commit's tree and `sha: null` entries for deletions, `POST /git/commits` (parent = base commit), `POST /git/refs` (`refs/heads/pidroid/edit-<gen>-<ts>`), `POST /pulls` against `main`. Returns the PR URL. The PR body lists generation, base commit and smoke results (spec D.3).
  - Rust `export_overlay(store, base) -> OverlayExport`.
  - Settings: a GitHub token field (write-only, "Fine-grained token for garyp/pidroid: Contents and Pull requests, read and write"), "Sent only to api.github.com", removable like other secrets.

- [ ] **Step 1: Failing tests (JS, fake `net` that records requests):** `pr_flow_calls_the_git_data_api_in_order`; `deleted_file_is_a_null_sha_tree_entry`; `refuses_when_the_commit_is_unknown_dirty_or_not_on_main`; `refuses_without_an_overlay`; `no_token_gives_a_clear_message` (egress's placeholder is refused: assert the tool's text mentions Settings); `body_lists_generation_commit_and_smoke`; `token_never_appears_in_any_tool_result`.
- [ ] **Step 2: Failing tests (Rust and Dart):** `overlay_export_includes_tombstones`; `github_binding_is_bound_to_api_github_com_only` (a request to another origin with the placeholder is refused, per `egress/secrets.rs::check_and_substitute`); Dart `token_field_saves_and_never_shows_the_value`.
- [ ] **Step 3: Implement; run** `npm test -- test/github.test.mjs`, `cargo nextest run -p pidroid-core jsbuild::export_overlay egress::secrets`, `flutter test test/settings/secrets_page_test.dart`; expected PASS. The `net` grants for `api.github.com` go through the normal grant card (no special case).
- [ ] **Step 4: Commit** by path.

---

### Task 18: Backup format bump

**Files:**
- Modify: `core/pidroid-core/src/export.rs` (`FORMAT: u64 = 3`; archive gains `js/overlay/` generations and `active`), the restore path, `core/pidroid-core/src/backup.rs` only if its stamp logic needs the interface version (it keys on the Durable version, so likely untouched; state in the commit if so), `core/pidroid-core/src/datadir.rs` table.
- Test: `export.rs` tests.

**Interfaces:**
- Produces: manifest `"format": 3` with `"jsInterface": <u32>` and `"baseCommit"`; restore refuses `format != 3` with the existing text (`This backup was made by a different version of PiDroid (format N).`); a restored overlay becomes the active generation only if every file's `base_hash` matches the installed APK's base manifest, otherwise the restored generation is stored and Task 16's rules run on first start. The bytecode cache is never exported.

- [ ] **Step 1: Failing tests:** `format_2_backup_is_refused`; `backup_round_trips_generations_and_active`; `restore_with_matching_base_activates`; `restore_with_a_different_base_runs_reconcile_on_first_start`; `cache_is_not_in_the_archive`; `overlay_over_the_size_cap_is_refused_at_export_not_truncated`.
- [ ] **Step 2: Implement; run** `cargo nextest run -p pidroid-core export`; expected PASS.
- [ ] **Step 3: Commit** by path.

---

### Task 19: Docs, agent docs and known limits

**Files:**
- Modify: `runtime-js/agent-docs/` (a page "Editing PiDroid's own code": the `edit_source` to `propose_source_change` flow, the card, "Applies when the agent is idle", `open_pull_request`, parked edits after an update), `README.md` and the architecture doc under `docs/` that describes the bundle and `build.rs`, `docs/superpowers/decisions/v2-list.md` (Phase 7 done, Phase 8 next), a new `docs/superpowers/decisions/2026-12-12-phase7-decisions.md` (R1-R9 with the question behind each, per CLAUDE.md "Autonomy between phases"), `ui/android/README.md` (Rolldown in the converter, the prefill step).
- Test: `runtime-js/test/agent-docs.test.mjs`, `runtime-js/test/resources.test.mjs`.

- [ ] **Step 1: Write the known limits** (verbatim topics): npm packages are not editable and not upgradable until the upgrades phase; edits that change the A2UI component catalog need a new APK, because the app draws those components (every other built-in change, tools, tool views, skills and the import map included, works from the phone, R1); an import outside the shipped npm closure fails (R2); one overlay is active at a time; the PR needs a build from a clean commit on `garyp/pidroid`; the trusted side is Phase 10, so this JS is untrusted (owner decision 13) and the diff card has no fingerprint.
- [ ] **Step 2: Failing doc tests:** the agent-docs test lists the new page and its tool names match `builtins.json`; run `npm test -- test/agent-docs.test.mjs test/resources.test.mjs`; fix; expected PASS.
- [ ] **Step 3: Commit** by path.

---

### Task 20: Journeys (emulator scripts) for the phase

**Files:**
- Modify: `scripts/emulator-release.sh`, the emulator journey definitions it drives (find them where `emulator-selftest.sh` and `SelfTestActivity` define journeys), `ui/android/app/src/debug/` (test-hook entries only in the debug APK).
- Test: the journeys themselves, run in Task 21.

- [ ] **Step 1: Add three journeys** (debug APK, mock model):
  1. `edit-builtin`: the agent calls `edit_source` on a harmless built-in text, `propose_source_change`, the card appears, tap Install, the agent restarts at idle, the changed text is visible in a following turn, rollback to base only restores it.
  2. `broken-edit`: an edit with a syntax error never produces a card, and the agent's turn shows the located error.
  3. `looping-edit-watchdog`: an approved edit that loops at load: after two boots the base runs and the Inbox shows the item (test hook: a flag to skip the smoke gate for this journey only, absent from release, checked by `release-check.sh`).
  Plus a cold-start timing line reporting first build time and cached boot time.
- [ ] **Step 2: Release-check** that no new test hook is in the release APK (positive control: the debug APK).
- [ ] **Step 3: Commit** by path.

---

### Task 21: Phase end: full test run and emulator runs

**Files:** none new (fixes go in separate commits).

- [ ] **Step 1: Environment:** `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370 PIDROID_REQUIRE_AUDIT=1`.
- [ ] **Step 2: Run** `scripts/test.sh` in full. Expected: every step runs (not skipped), including cargo deny with the new Rolldown crates, npm audit, the Flutter and Android steps, `release-check.sh` on the release APK (x86_64 check with `--abi x86_64`).
- [ ] **Step 3: Emulator runs** (CLAUDE.md flow, `runcloud` CLI upload, Android 16 x86_64): install the debug APK, run the Task 20 journeys; then the release-style APK for the numbers: **cached boot** median against the 955 ms and 557 ms gates, **first build** (clear the cache and `js/` data) under 20 s, APK size delta. Record every number in the phase decisions file.
- [ ] **Step 4: If a gate regressed against Task 1's spike numbers, stop and report to the controller** before closing the phase.
- [ ] **Step 5: Present the phase's rulings (R1-R9, with the controller's rulings) and the numbers to the owner at the end of the phase** (CLAUDE.md "Autonomy between phases"), and plan Phase 8 (extension surfaces) without waiting.
- [ ] **Step 6: Commit** the decisions file by path.

---

## Self-review (run 2026-12-12)

- **Spec coverage:** A.1 source in APK: Task 4; A.2 effective tree: Task 10; A.3 build and ported plugins: Tasks 2, 3, 5; A.4 cache and core-supplied bytes: Tasks 7, 8; A.5 interface version: Task 6; A.6 failure: Tasks 8, 12, 15; B tools, checks, card, install, rollback, scope: Tasks 11-14; C reconcile: Task 16; D github and token: Task 17; E backup: Task 18; prefilled cache: Task 9; risks 1-4: Task 1 plus Task 3 (parity) plus Task 5 (limits); calls 1-8: gate (Task 1), whole-overlay parking (16), shared Rust build in tests (7, 8), idle install (14), PR rules (17), pinned interface (6), watchdog (15), native pieces (8, 14, 17). Phase-end runs: Task 21. Docs and limits: Task 19.
- **Controller rulings:** R1 revised (Task 8a added; Tasks 2, 9, 12, 14, 19 amended), R3 as Task 2a, R2 and R4 to R9 approved as written.
- **Type consistency:** `Tree`, `BuildOutput`, `CacheKey`, `CachedBuild`, `Overlay`, `OverlayEntry`, `DraftSet`, `CandidateReport`, `SmokeStep`, `GenMeta`, `INTERFACE_VERSION` are defined once (Tasks 2, 8, 10, 11, 12, 6) and used by the same names later.
- **Open dependencies on the controller:** none besides Task 1's gates (R3, R4, R9 approved).
