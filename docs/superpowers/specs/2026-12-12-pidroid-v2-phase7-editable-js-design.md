# PiDroid v2 Phase 7: editing PiDroid's own JS on the phone (design)

Status: approved by the owner, 2026-12-12. Numbering per `docs/superpowers/decisions/v2-list.md` (second pass).

## Intent

The owner wants to change as much of PiDroid as possible from the phone, so that later phases can be built from
inside the app. Rust, Kotlin and Flutter need an APK, so those layers stay as thin as possible. Native changes are not
an exception, but they are kept to a minimum. Phase 7 is the first step: PiDroid's **own** JS (everything under
`runtime-js/src`, the 17 built-in extensions included) becomes editable on the phone, and the edits flow back into git
through a pull request.

## Decisions taken with the owner (2026-12-11/12)

1. **One loading path.** The APK ships TypeScript source and npm packages, never a precompiled bundle. The phone
   always builds and compiles the JS before loading it, and caches the compiled bytecode. There is no fallback bundle
   with separate behaviour. Tests, debug builds and release builds all use this path.
2. **On-device bundler: Rolldown** (Rust, 1.5.0 on crates.io, built on oxc, which the converter already uses). It runs
   in the existing isolated converter process. No Node on the phone.
3. **Local edits are changes against a base version** (the APK's source). An APK update keeps an edit whose base is
   unchanged. It parks an edit whose base changed: the phone runs the new base, and the agent proposes the re-applied
   edit. An edit identical to the new base is dropped (it has been upstreamed).
4. **Edits go back to git through a pull request** that PiDroid opens on `garyp/pidroid`.
5. **This JS is untrusted** (owner decision 13). Approving an edit uses the diff card, as installed extensions do, with
   no fingerprint. No per-extension isolation.
6. **Not in this phase:**
   - **Upgrading npm packages** (Pi Durable, pi-ai and the rest): a later phase, with npm resolution on the phone. The
     owner leans to Deno's `deno_npm`.
   - **Extension surfaces:** Phase 8.
   - **The signed trusted side:** Phase 10. Its decisions are recorded at the end of this document.

## What exists today (recon 2026-12-12)

- **The bundle.**
  - `runtime-js/build.mjs` (esbuild 0.28.2) writes `dist/agent`: about 7.3 MB in 35 files, with lazy chunks from
    `splitting`.
  - `core/runtime/build.rs` compiles it to QuickJS bytecode at build time and embeds it.
  - The runtime child loads only that embedded bytecode: `own_bytecode`, and `admit_bytecode` (`runtime/quickjs.rs:694`)
    accepts only byte-equal input.
  - `check_started` (`runtime_child/remote.rs:865`) compares a build-time bundle hash.
  - Boot medians on the emulator: bytecode 868 ms, preinstalled 506 ms.
- **Built-ins.** They are statically imported in `harness-adapter.ts` and cannot be edited, overridden or turned off:
  `is_reserved_name`, and `edit_extension` refuses them (`ext/proposal.rs:491`).
- **Installed extensions** have the full pipeline:
  - drafts, `edit_extension` and `ext_propose`;
  - Rust snapshots and pins (`ext/snapshot.rs`, `store.rs`);
  - transpile (oxc) in the converter;
  - sandbox tests;
  - the Inbox card (`ui/lib/trusted/extension_card.dart`);
  - hot-load, and rollback with `set_extension_active`.

  Phase 7 reuses this shape.
- **Interfaces.** There is no core↔JS interface version today; compatibility rests on the identical bundle hash.
- **The build commit.** It is known at runtime: `ui::debug_info::GIT_COMMIT`, from `core/pidroid-core/build.rs`.
- **GitHub.** Nothing talks to it yet. Egress already injects sealed secrets bound to origins (`egress/secrets.rs`).

## Design

**Prefilled cache (owner, 2026-12-12).** The APK build runs the same Rolldown build and the same QuickJS
compilation on the APK's own source, and ships the result as the bytecode cache's first entry, keyed exactly as in
A4. It is one loading path with a warm cache: only edits pay the on-phone build. The tests build the base on the
phone's path on every run, so that path stays exercised.

### A. The source tree and the build

1. **Source in the APK.** The APK's resources carry:
   - `runtime-js/src` (TypeScript);
   - the production npm packages from `package-lock.json` (no dev dependencies, no esbuild binaries);
   - the build configuration;
   - a manifest with each file's hash, the build commit and the interface version.

   This is the **base**. It reuses the existing resources mechanism (`resources.rs`: an embedded gzip tar, unpacked
   once, with a stamp).
2. **The effective tree** is the base plus the active **overlay**: the files edited or added on the phone. It lives in
   the data dir and is owned by Rust. Each overlay file records the hash of the base file it replaced, or "new".
3. **The build.**
   - Rust asks the converter process to run Rolldown on the effective tree. The output matches today's: an ESM entry,
     lazy chunks and a manifest.
   - Today's two esbuild plugins (`pidroidModules` and `unusedPrelude`, `runtime-js/build-plugin.mjs`), the aliases
     and shims, and code splitting are ported to Rolldown equivalents, with plugins written in Rust.
   - The runtime child then compiles each module to bytecode.
4. **The bytecode cache.**
   - It is keyed by: the effective tree's hash, the Rolldown version, the QuickJS version, and the interface version.
   - The core stores it in the data dir. A cache hit skips steps 3 and 4.
   - It replaces today's embedded bytecode. The child loads the bytes the core gives it: `admit_bytecode` and
     `own_bytecode` are replaced by a load from core-supplied bytes. That is safe, because the child is already
     untrusted and isolated.
5. **The interface version.**
   - It is one integer constant, in Rust and in `runtime-js/src`.
   - The child reports it in `Started`, replacing the bundle hash check.
   - A mismatch refuses the overlay and boots the base. The Inbox says why.
6. **Failure.**
   - If a build or boot of the effective tree fails, PiDroid boots the base and parks the overlay, with the error in
     the Inbox.
   - If the base itself fails to build, that is a release bug: the APK's own tests build the base on every run.

### B. Editing

1. **Tools.**
   - `edit_source(path)` copies an effective-tree file into `/workspace/src-drafts/`, as `edit_extension` does.
   - The agent edits the drafts with the normal file tools.
   - `propose_source_change` sends the draft set to Rust.
2. **Rust's checks.** Rust:
   - snapshots the drafts and pins their hash;
   - builds the candidate tree;
   - boots it in a sandbox runtime child against the in-app mock provider;
   - runs a smoke suite: boot, one turn, one tool call, one A2UI render.

   Only a passing candidate reaches the card. Running `npm test` on the phone is out of scope (it needs Node), so the
   smoke suite stands in for it.
3. **The card.** It shows:
   - the file diff, with the same cut rules as the extension card (W14);
   - the build and smoke results;
   - the base each file was edited from.
4. **Install.** On approval, Rust installs exactly the snapshot it showed as the new overlay generation, then
   restarts the runtime child on the new build. The task Durable keeps resumes after the restart.
5. **Rollback.** Generations are kept, and rollback to any generation, including "base only", is one tap in Settings.
6. **Scope.** Every file under `runtime-js/src` is editable, including `harness-adapter.ts` and the built-ins. npm
   packages are not, until the upgrades phase.

### C. APK updates

On the first start after an APK update, for each overlay file:

- **Base hash unchanged:** keep it.
- **The new base file equals the overlay:** drop it, because it was upstreamed.
- **Otherwise:** park it.

If anything was parked, PiDroid boots without the parked files and files an Inbox item. From that item the agent
re-applies the edits against the new base, and the result goes through B as a normal proposal.

An interface-version change parks every overlay file.

### D. Pull requests back to git

1. **A built-in `github` extension.** It is JS, so it is editable itself. Its tool `open_pull_request(title, body)`
   creates a branch from the APK's build commit with the overlay's files, using GitHub's REST Git Data API (blobs,
   tree, commit, ref), then opens a PR against `main`. No git on the phone.
2. **The token.**
   - It is a fine-grained GitHub token for `garyp/pidroid` (Contents and Pull requests: read/write), entered in
     Settings.
   - It is sealed and bound to `api.github.com` by egress, so JS never sees it.
   - Each call goes through the normal `net` grants.
3. **The PR body** lists the overlay generation, the base commit and the smoke results.
4. **After the PR merges,** the next APK carries the edits, and C drops them from the overlay.

### E. Backup and a new phone

The backup format gains the overlay generations, as a version bump with no migration (the pre-release data policy).
A restored overlay becomes active only if its base matches the installed APK; otherwise C applies.

## Constraints

- Pre-release data policy (CLAUDE.md): bump the version of every changed stored format, refuse older data, and write
  no migrations.
- Dependencies: the Rolldown crates are new Rust dependencies. They are widely used (Vite's bundler), so CLAUDE.md
  allows them. Cross-compiling them for Android has to be checked first.
- The release build must keep `scripts/release-check.sh` green, with no test hooks in release.

## Risks and the builder's first task

1. **First-start build time on a phone is unknown.** A Rolldown build of about 7 MB plus QuickJS compilation could take
   seconds. **Task 1 is a spike:**
   - build the base with Rolldown in the converter on the emulator, and on arm64 if possible;
   - measure the build, the compile and the cached boot;
   - report against today's 868 ms and 506 ms.

   Proposed gates, which the spike confirms or the controller revises:
   - a cached boot no slower than today's bytecode boot plus 10%;
   - a first build under 20 s, with a progress screen.
2. **Rolldown versus esbuild output differences.** The existing Node test suite (`npm test`, conformance) runs on
   Rolldown's output in CI, and esbuild is removed from the build.
3. **APK size.** Source plus production packages, compressed, against today's bytecode. Measure it in the spike.
4. **Converter limits.** Rolldown must run within the converter's time and memory limits, or those limits must be
   raised for the build only.

## Controller's calls after the builder check (2026-12-12)

1. **The spike is a hard gate.** If Rolldown won't cross-compile, won't fit the converter, or misses the gates, work
   stops and the controller brings the numbers to the owner before anything else is built.
2. **Parking after an APK update is checked as a whole.** Section C's per-file rules give a candidate tree. That tree is
   built and smoke-tested before it boots. If it fails, the whole overlay is parked, not part of it.
3. **Tests use the same Rust build code.** Rolldown runs on the host from the same Rust crate the converter uses. Rust
   tests share one cached build per test run, and CI builds the base the same way.
4. **An install takes effect at the next idle moment.** The runtime child restarts only when no turn is running, so a
   live turn is never cut off. The card says "Applies when the agent is idle".
5. **Pull requests:**
   - An overlay can delete files (a tombstone entry), and the PR deletes them.
   - `open_pull_request` refuses when the build commit is `unknown`, `-dirty`, or not on `garyp/pidroid`.
   - The PR's base is the overlay's recorded base commit.
6. **The interface version is enforced.** A test pins a hash of the host-function list and the wire types. Changing
   either fails the test until the version constant is bumped. The smoke suite also exercises one call per host
   function group.
7. **Boot watchdog.** Two consecutive failed or crashed boots of an overlay boot the base and park the overlay, with an
   Inbox item. Rollback lives in native Settings, so it is always reachable.
8. **Native pieces in this phase's APK:**
   - a GitHub token field in Settings, beside the existing key fields;
   - the first-build progress screen;
   - the rollback list.

## Left to the builder

- The Rolldown plugin API details, the chunk naming, and the manifest format.
- The cache's eviction policy (keep the current and previous builds).
- The exact smoke suite and its mock answers.

## Decided for Phase 10 (the trusted side), recorded here so they are not lost

- **The two-actor split.** The untrusted actor is the Durable harness, extensions and model output. The trusted actor
  is a separate JS process holding the permission logic. A thin Rust kernel sits underneath.
- **The kernel floor: thin plus grant records.** The kernel keeps:
  - secrets bound to their hosts;
  - signature checks;
  - process isolation;
  - the grant store.

  Only the user's answer on a native approval card creates a grant, and trusted JS can only narrow access.
- **Trusted code is signed.** It is signed by a key in Android's keystore that is unlocked by the owner's fingerprint.
  - The kernel checks the signature on every load.
  - `eval`, `Function` and dynamic loading are off in the trusted context.
  - The trusted code bundled in the APK is trusted through the APK signature.
  - A new fingerprint enrollment does **not** invalidate the key.
- **Each trusted update shows** a diff, an independent model's security summary (a model with no access to the
  conversation) and test results, then needs the fingerprint. Rollback is one tap, also with the fingerprint.
- **New phone:** the backup carries trusted edits, which are re-approved with the new phone's key.
