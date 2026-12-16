# Editing PiDroid's own JS through git: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** PiDroid's JS becomes an ordinary git working copy on the phone, shipped in the APK, that the agent commits to
and the user installs from by approving a commit; after an APK update Rust rebases the installed commits at the first
start.

**Architecture:** The JS build packs the build commit as a one-commit git pack, embedded in the base archive. Rust keeps
its own trusted bare store (`<data>/js/git`) and seeds the user's working copy (`/files/repos/pidroid`) from it. A
proposal names a commit; Rust imports it from the working copy into the store (gix verifies every object), takes the
overlay from its `runtime-js/src`, and the existing candidate, card and install path runs. The first-start setup step
(`jsbuild/reconcile.rs`) replays the installed commits onto the new base in the store with gix cherry-picks.

**Tech Stack:** Rust (gix 0.91 with merge and worktree checkout), TypeScript on QuickJS (isomorphic-git 1.45.12),
Node build scripts, Flutter for the card.

**Spec:** `docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md`. Background:
`docs/superpowers/specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md` (parts A and E stay).

## Global Constraints

- Offline: nothing in seeding, proposing, installing, rolling back or the first-start replay touches the network.
- Rust is the only boundary. The working copy is untrusted input: Rust opens it isolated (no config includes, no
  alternates, no hooks, no system or user config) and decides ancestry only from `BaseManifest::repo_commit`, never
  from a ref or tag.
- Rust's store `<data>/js/git` is written only by Rust; generations stay Rust's own copies under `<data>/js/overlay/`.
- Pre-release data policy: bump `JS_DATA_VERSION` (`jsbuild/source.rs`, 1 → 2) and `OVERLAY_VERSION`
  (`jsbuild/generations.rs`, 2 → 3); older data is refused with the existing "delete the data dir" error. No migration.
- Overlay rules are unchanged: paths `src/...`, `Overlay::validate`, `MAX_FILES` 128, `MAX_FILE_BYTES` 512 KiB,
  `MAX_TOTAL_BYTES` 4 MiB, `FILE_TYPES`.
- Import caps for a proposal: at most 1,000 commits walked, objects of at most 16 MiB each, 64 MiB imported in all.
- Names: tag `pidroid-base-<12 hex of the shipped commit>`; rebased ref `refs/pidroid/rebased/<12 hex of the new base>`;
  working copy `/files/repos/pidroid`, branch `main`, remote `origin` = `https://github.com/garyp/pidroid`.
- Dirty-build commit message, and the root-commit message of a build without git: `Uncommitted changes in this build`.
- CLAUDE.md rules for comments (no process labels or history), copy, dependencies and commits (by path, never
  `runtime-js/dist`, never format generated code).

## Review Focus

1. A proposal whose commit is not a descendant of the shipped commit (a fresh `git init`, a commit from another clone,
   a branch based on an older APK): refused with a sentence that says how to fix it, nothing staged. Pinned in Task 4.
2. A working copy the user deleted, corrupted or replaced (missing objects, a `.git` that is a file, a symlinked
   `.git`, a pack whose hash doesn't match): the proposal is refused, the installed generation keeps running, and the
   first-start replay still works from the store. Pinned in Tasks 3, 4 and 6.
3. An APK update while the working copy has uncommitted changes or a different branch checked out: the replay never
   touches the working tree or any branch; only the tag and `refs/pidroid/rebased/...` appear. Pinned in Task 6.
4. A first start cut off while seeding or replaying: the next start finishes the job, with no half-written working
   copy left that blocks seeding. Pinned in Tasks 3 and 6.
5. A commit that changes files outside `runtime-js/src` (Rust code, docs) together with JS: the JS installs, the rest
   is counted on the card, and the replay carries the whole commit. Pinned in Tasks 4 and 6.

---

### Task 1: gix spike and the store module

A hard gate, as the Phase 7 Rolldown spike was: if gix with the needed features does not cross-compile for
`aarch64-linux-android` and `x86_64-linux-android`, or cannot do the cherry-pick and checkout below, stop and report
to the controller with the errors before any other task.

**Files:**
- Modify: `core/pidroid-core/Cargo.toml` (gix 0.91, `default-features = false`, the smallest feature set that gives
  isolated open, object read/write, `merge`, and worktree checkout; no network or credential features)
- Create: `core/pidroid-core/src/jsbuild/git.rs`
- Modify: `core/pidroid-core/src/jsbuild/mod.rs`
- Test: unit tests in `git.rs` (fixture repositories made with the `git` binary in a temp dir)

**Interfaces:**
- Produces, in `jsbuild::git`:
  - `pub fn open_isolated(git_dir: &Path) -> Result<gix::Repository, GitError>`: `gix::open_opts` with isolated
    options (no includes, no system/user/env config, no alternates honoured; a `.git` that is a file or symlink is
    refused).
  - `pub fn files_under(repo: &gix::Repository, commit: gix::ObjectId, prefix: &str) -> Result<BTreeMap<String, Entry>, GitError>`
    where `pub enum Entry { File { bytes: Vec<u8> }, Other { kind: &'static str } }` (`Other` for a symlink,
    submodule or executable file); paths are relative to `prefix`.
  - `pub fn is_ancestor(repo, ancestor: ObjectId, tip: ObjectId, max_commits: usize) -> Result<bool, GitError>`.
  - `pub fn first_parent_chain(repo, from_excl: ObjectId, tip: ObjectId, max: usize) -> Result<Vec<ObjectId>, GitError>`
    (oldest first; `GitError::MergeCommit(id)` on a commit with more than one parent).
  - `pub fn cherry_pick(repo, commit: ObjectId, onto: ObjectId) -> Result<Picked, GitError>` with
    `pub enum Picked { Commit(ObjectId), Empty, Conflict { paths: Vec<String> } }`; writes the new commit (same author
    and message, committer "PiDroid") into `repo`, moves no ref.
  - `pub fn import(from: &gix::Repository, into: &gix::Repository, tip: ObjectId, stop: ObjectId, caps: ImportCaps) -> Result<Vec<ObjectId>, GitError>`:
    copies every object reachable from `tip` and not from `stop` (stop's own objects are already in `into`), returns
    the commits oldest first. `ImportCaps { max_commits: 1000, max_object: 16 MiB, max_total: 64 MiB }`.
  - `pub fn checkout(repo: &gix::Repository, commit: ObjectId, workdir: &Path) -> Result<(), GitError>`: writes the
    tree and the index (gix worktree-state checkout).
  - `pub enum GitError` (thiserror), with `MergeCommit(ObjectId)`, `TooLarge`, `NotFound`, `Refused(String)`, `Io`.

- [ ] **Step 1: Failing tests** in `git.rs`: `cherry_pick_applies_non_overlapping_change` (base has `a.ts` lines 1-10;
  user commit edits line 2; new base edits line 9; result has both), `cherry_pick_reports_conflict_paths` (both edit
  line 2 → `Conflict { paths: ["a.ts"] }`), `cherry_pick_of_upstreamed_change_is_empty`, `files_under_marks_symlinks`,
  `first_parent_chain_refuses_merges`, `import_respects_caps` (a 17 MiB blob → `TooLarge`), `open_refuses_symlinked_git_dir`,
  `checkout_writes_tree_and_index` (then `git status --porcelain` in the dir prints nothing).
- [ ] **Step 2:** Run `cargo nextest run -p pidroid-core --lib -E 'test(/jsbuild::git::/)'`; expect compile failures.
- [ ] **Step 3:** Implement with gix's own APIs (`Repository::merge_trees` for the cherry-pick, upstream
  `gix/src/repository/merge.rs`; the worktree-state checkout). Cite the upstream files in the module doc.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5: Cross-compile:** with `ANDROID_NDK_HOME` set, run `scripts/build-android-libs.sh /tmp/libs arm64-v8a,x86_64`;
  expect success. Record the library size change (`libpidroid_core.so`) in the commit message.
- [ ] **Step 6:** Commit `Cargo.toml`, `Cargo.lock`, `jsbuild/git.rs`, `jsbuild/mod.rs`.

### Task 2: the shipped repository in the base archive

**Files:**
- Create: `runtime-js/scripts/pack-repo.mjs`; Test: `runtime-js/test/pack-repo.test.mjs`
- Modify: `runtime-js/build.mjs` (call it after `packSource`), `core/pidroid-core/build.rs` (`embed_base`),
  `core/pidroid-core/src/jsbuild/source.rs` (`BaseManifest`, `JS_DATA_VERSION`)

**Interfaces:**
- `packRepo(repoRoot: string, outDir: string): {commit: string, dirty: boolean}` writes `outDir` =
  `runtime-js/dist/repo/` holding `pack-<hash>.pack`, `pack-<hash>.idx` and `commit` (40 hex). The pack holds the
  commit object and every tree and blob of its tree (`git pack-objects` from the list `git rev-list --objects -n1`),
  never its parents.
  - Clean checkout: the commit is `HEAD`.
  - Tracked files differ from `HEAD`: a temporary repository (`git init` in a temp dir, `GIT_DIR` set, never the
    developer's repo) gets `HEAD`'s objects and a commit of the working tree with message
    `Uncommitted changes in this build`, parent `HEAD`; the pack holds both commits' new objects, and `commit` is the
    new one.
  - No `.git` (a source tarball): a temporary repository gets the files under the repository root (`git add -A`, so
    `.gitignore` applies) as a root commit with that message. No `git` binary at all: the build fails with
    `pack-repo: git is needed to build PiDroid's shipped repository`.
- `BaseManifest` gains `pub repo_commit: String` (40 hex). `build.rs` packs `dist/repo/` into the archive under `repo/`,
  outside `files` (like `base-cache/`), and fails the build if `dist/repo/commit` is missing.
- `JS_DATA_VERSION` = 2.

- [ ] **Step 1: Failing tests** (`node --test`): `packs_head_of_a_clean_repo` (a temp repo with two commits; the pack
  has one commit object, its id is `HEAD`, `git index-pack --verify` passes; unpacking into an empty repo with a
  `shallow` file lets `git log` show exactly one commit), `packs_dirty_tree_as_a_commit_on_head` (message
  `Uncommitted changes in this build`, its tree has the edited file; the developer repo's refs and objects are
  unchanged), `never_writes_into_the_developer_repo` (object count before and after equal).
- [ ] **Step 2:** Run `npm test -- test/pack-repo.test.mjs`; FAIL.
- [ ] **Step 3:** Implement; wire into `build.mjs`; add the manifest field and the `repo/` entry in `build.rs`.
- [ ] **Step 4:** `npm test` and `cargo nextest run -p pidroid-core --lib -E 'test(/jsbuild::source/)'` pass; add
  `manifest_names_the_shipped_commit` (the manifest's `repo_commit` equals `dist/repo/commit`, 40 hex).
- [ ] **Step 5:** Commit the scripts, test and Rust files (not `runtime-js/dist`).

### Task 3: the store and the working copy at first start

**Files:**
- Create: `core/pidroid-core/src/jsbuild/repo.rs`; Test: `core/pidroid-core/tests/source_repo.rs`
- Modify: `core/pidroid-core/src/jsbuild/source.rs` (`install_base` calls the seeding), `core/pidroid-core/src/agent.rs`
  (the write grant), `core/pidroid-core/src/jsbuild/mod.rs`

**Interfaces:**
- Consumes: Task 1's `open_isolated`, `checkout`; Task 2's `BaseManifest::repo_commit` and `repo/` files.
- Produces, in `jsbuild::repo`:
  - `pub const WORKING_COPY: &str = "/files/repos/pidroid";`
  - `pub fn store_dir(root: &Path) -> PathBuf` (`<data>/js/git`, a bare repository).
  - `pub fn seed(root: &Path, vfs_files: &Path, base: &BaseTree) -> io::Result<SeedReport>`:
    1. adds the shipped pack to the store if absent (copy, then fsync) and records `<store>/shallow`;
    2. if `<files>/repos/pidroid` does not exist: builds it in `<files>/repos/.pidroid-seed-<pid>` (`.git` with the
       pack, `shallow`, `HEAD` → `refs/heads/main` at the shipped commit, the tag, `origin`; then `checkout`) and
       renames it into place, so a cut-off start leaves only a temp folder, removed on the next call;
    3. if it exists and is a git repository Rust can open: copies the pack into its `.git/objects/pack` and adds the
       tag; touches nothing else; if it is not a repository: leaves it alone and reports `SeedReport::NotARepo`.
  - `pub enum SeedReport { Created, Updated, Unchanged, NotARepo }`.
- The first `Created` also sets an always-allow write grant on `/fs/files/repos/pidroid` (prefix), via
  `GrantSpec { verb: Verb::Write, matching: Match::Prefix, mode: Mode::Allow, scope: GrantScope::Always, .. }`, once:
  never again after the user revokes it.

- [ ] **Step 1: Failing tests** in `tests/source_repo.rs`: `first_start_creates_a_clean_working_copy` (`git -C ... status
  --porcelain` empty; `git log --oneline` one commit; `git tag` lists `pidroid-base-<12 hex>`; remote URL as above),
  `second_start_changes_nothing`, `update_adds_the_new_pack_and_tag_only` (with a commit and an uncommitted edit in the
  working copy beforehand: both survive, `HEAD` unchanged), `a_cut_off_seed_is_cleaned_up`, `a_non_repo_folder_is_left_alone`,
  `the_write_grant_is_set_once` (revoke, restart: no new grant).
- [ ] **Step 2:** Run `cargo nextest run -p pidroid-core --features test-hooks --test source_repo`; FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit.

### Task 4: proposing a commit

**Files:**
- Modify: `core/pidroid-core/src/jsbuild/proposal.rs` (replace the drafts with a commit; remove `edit_host_fn`,
  `snapshot_drafts*`, `DRAFTS`, `DELETED_SUFFIX`, `DraftSet` → `ProposedCommit`), `core/pidroid-core/src/agent.rs`
  (remove the `source_edit` host function), `core/pidroid-core/src/jsbuild/generations.rs` (`GenMeta`,
  `OVERLAY_VERSION` 3), `core/pidroid-core/src/jsbuild/candidate.rs` (`HOST_GROUPS` loses `source_edit`),
  `runtime-js/src/builtins/source-edit/index.ts`, `runtime-js/src/smoke.ts`
- Test: `core/pidroid-core/tests/source_edit.rs` (rewritten), `runtime-js/test/source-edit.test.mjs` (rewritten)

**Interfaces:**
- Consumes: Task 1 (`import`, `is_ancestor`, `files_under`, `first_parent_chain`), Task 3 (`store_dir`,
  `WORKING_COPY`).
- Host function `source_propose` args: `{description: string, ref?: string}` (`ref` defaults to `HEAD`; a branch,
  tag or 40-hex id, resolved in the working copy).
- `pub struct ProposedCommit { pub overlay: Overlay, pub digest: [u8; 32], pub commit: String, pub messages: Vec<String>, pub outside_src: usize }`
  replaces `DraftSet`; `StagedSource.drafts` becomes `StagedSource.proposed: Arc<ProposedCommit>`.
- `GenMeta` gains `pub commit: String`; `base_commit` holds `BaseManifest::repo_commit`.
- Steps Rust takes, in order: open the working copy isolated; resolve `ref`; `import` into the store with
  `stop` = the shipped commit (refused if the walk never reaches it: not a descendant); `files_under(.., "runtime-js/")`
  at the commit and at the shipped commit; the overlay is their difference with each entry's `base_hash` from the base
  manifest; any `Entry::Other` under `runtime-js/src` refuses; files outside `runtime-js/src` that differ are counted
  in `outside_src`; `Overlay::validate`; messages are the first lines of the chain's commits (at most 20, each cut to
  200 chars).
- Refusal texts (exact):
  - not a descendant: `This commit isn't based on the PiDroid version you have installed (<12 hex>). Rebase it onto the tag pidroid-base-<12 hex> and propose again.`
  - no working copy: `There is no PiDroid repository at /files/repos/pidroid.`
  - a non-file: `<path> is a <kind>; only regular files can be installed.`
  - no change: keep `NO_CHANGE`'s text, reworded to `this commit's runtime-js/src is the same as what runs now`.
- The `source-edit` built-in keeps only `propose_source_change({description, ref?})`; its description explains the
  workflow in four sentences: the repository at `/files/repos/pidroid`, edit `runtime-js/src` with the file tools,
  commit with the `git` tool, then propose; after an update, rebase onto the newest `pidroid-base-*` tag.

- [ ] **Step 1: Failing tests** in `tests/source_edit.rs`: `a_commit_on_the_shipped_base_reaches_the_card`,
  `a_commit_from_an_unrelated_history_is_refused` (exact text above), `a_symlink_under_src_is_refused`,
  `files_outside_src_are_counted_not_installed` (a commit touching `README.md` and `src/agent.ts`: overlay has one file,
  `outside_src` 1), `a_deleted_working_copy_refuses_and_the_generation_keeps_running`,
  `a_corrupt_object_is_refused` (overwrite a loose object's bytes), `the_card_lists_commit_messages`.
  In `source-edit.test.mjs`: the built-in registers exactly one tool, and `ref` is passed through.
- [ ] **Step 2:** Run `cargo nextest run -p pidroid-core --features test-hooks --test source_edit --test source_install --test source_card`
  and `npm test -- test/source-edit.test.mjs`; FAIL.
- [ ] **Step 3:** Implement; update `source_install.rs` and `source_card.rs` callers to make proposals from commits
  (a test helper `commit_change(root, path, from, to) -> String` in `tests/common` that edits the working copy and
  commits with the `git` binary).
- [ ] **Step 4:** Tests pass; `npm run typecheck` clean.
- [ ] **Step 5:** Commit.

### Task 5: the card shows the commit

**Files:**
- Modify: `core/pidroid-core/src/jsbuild/card.rs` (`SourceCard` gains `commit: String` (12 hex), `messages: Vec<String>`,
  `outside_src: usize`), the UI type for the source proposal in `core/pidroid-core/src/ui/api/types.rs`, the frb
  bindings (regenerate from `ui/` with `flutter_rust_bridge_codegen generate`), the Flutter source-proposal card
  (find it from `sourceProposal` in `ui/test/chat_fixtures.dart`)
- Test: `core/pidroid-core/tests/source_card.rs`, the card's Flutter widget test

**Interfaces:** the card shows, above the files: `Commit <12 hex>`, then the messages as a list (agent text, in an
`AgentContentFrame`), then, when `outside_src > 0`, `<n> other files in this commit aren't installed on the phone.`
(`1 other file … isn't …` for one).

- [ ] **Step 1: Failing tests:** `card_carries_commit_and_messages` (Rust); Flutter `source_card_shows_commit_and_messages`
  and `source_card_counts_files_outside_src` (singular and plural texts).
- [ ] **Step 2:** Run the two tests; FAIL.
- [ ] **Step 3:** Implement; regenerate frb.
- [ ] **Step 4:** Tests pass; `flutter analyze` clean.
- [ ] **Step 5:** Commit (generated files by path, unformatted).

### Task 6: the first-start replay

**Files:**
- Modify: `core/pidroid-core/src/jsbuild/reconcile.rs` (the per-file rules and `PARKED_DIR` go; the write order,
  deferral, notice record and watchdog exemption stay), `core/pidroid-core/src/ui/inbox.rs` (the notice texts),
  `core/pidroid-core/src/export.rs` (the `src-parked` note goes)
- Test: `core/pidroid-core/tests/source_install.rs` (the update cases), unit tests in `reconcile.rs`

**Interfaces:**
- Consumes: Task 1 (`first_parent_chain`, `cherry_pick`, `files_under`), Task 3 (`store_dir`, seeding has added the
  new pack), Task 4 (`GenMeta.commit`).
- `reconcile(env, old: &GenMeta, overlay, new_base)` becomes: chain = `first_parent_chain(store, old.base_commit, old.commit)`;
  pick each onto the new base in turn; `Empty` is dropped; `Conflict` or `MergeCommit` stops with
  `Outcome::Conflict { commit: String, paths: Vec<String> }`; a clean chain's tip gives the candidate overlay
  (Task 4's diff against the new shipped commit), evaluated as today; pass → `Outcome::Applied` with the new
  generation's `commit` = the tip, and the ref `refs/pidroid/rebased/<12 hex of new base>` written into the working
  copy (objects copied with `import`, then the ref; skipped without error when the working copy is missing or not a
  repository). An interface change → `Outcome::Conflict` with every commit's paths, without picking.
- `Outcome` becomes `Applied | Conflict { commit, paths } | Failed(String) | Deferred(String)`; `ParkedFile` and
  `Reconciled::parked` go.
- Inbox texts (exact):
  - applied: `PiDroid was updated, and your changes to its own code were carried over to the new version (branch pidroid/rebased/<12 hex>). Move your branch there before your next change.`
  - conflict: `PiDroid was updated, and your change "<first line of the commit>" conflicts with the new version in <paths, as today's list>. PiDroid is running without your changes for now. Ask the assistant to rebase your branch onto the tag pidroid-base-<12 hex>.`
  - failed: keep today's whole-parked text with the reason.

- [ ] **Step 1: Failing tests** in `source_install.rs`: `update_with_a_clean_change_carries_it_over` (two commits that
  don't touch the files the new base changed: the new generation is active, its `commit` is a new id whose parent
  chain reaches the new base, the working copy has the rebased ref, `HEAD` and the working tree untouched),
  `update_with_overlapping_change_boots_the_base_and_names_the_commit`, `upstreamed_commit_is_dropped`,
  `a_merge_commit_in_the_chain_counts_as_a_conflict`, `interface_change_lists_every_commit`,
  `replay_works_with_the_working_copy_deleted` (no ref written, generation still carried over),
  `cut_off_replay_reruns` (the existing `fail_next_install_before_flip` hook), `a_change_outside_src_rides_along`
  (the rebased commit still has the `README.md` change).
- [ ] **Step 2:** Run `cargo nextest run -p pidroid-core --features test-hooks --test source_install -E 'test(/update|replay|upstreamed|merge|interface|outside/)'`; FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests pass, and the rest of `source_install` still passes.
- [ ] **Step 5:** Commit.

### Task 7: publishing goes through git

**Files:**
- Delete: `runtime-js/src/builtins/github/` (index and package), `runtime-js/test/github.test.mjs`,
  `core/pidroid-core/src/jsbuild/export_overlay.rs`
- Modify: `runtime-js/src/derived.ts` (`BUILTINS`), `runtime-js/src/harness-adapter.ts` (install list),
  `core/pidroid-core/src/agent.rs` (the `js_overlay_export` host function), `core/pidroid-core/src/jsbuild/mod.rs`,
  `core/pidroid-core/src/secrets/presets.rs` (the GitHub token's doc names the `git` tool's push),
  `runtime-js/src/builtins/source-edit/index.ts` (one sentence: to share a change, push a branch with the `git`
  tool's `push` and `args.pullRequest`; when the remote lacks the base commit, fetch `origin/main` and cherry-pick
  your commits onto it first)
- Test: `runtime-js/test/derived.test.mjs` (or wherever `describe_derived_lists_every_builtin_and_its_tools` lives),
  the Rust built-in name list tests

- [ ] **Step 1:** Update the derived-list and reserved-name tests to the list without `github`; run; FAIL.
- [ ] **Step 2:** Delete and update the files above.
- [ ] **Step 3:** `npm test`, `npm run typecheck` and `cargo nextest run -p pidroid-core --features test-hooks -E 'test(/builtin|registry_names|derived/)'`
  pass; `rg -n "open_pull_request|js_overlay_export|src-drafts|src-parked|edit_source" --glob '!**/dist/**' --glob '!docs/**'`
  prints only the journey file (Task 9).
- [ ] **Step 4:** Commit.

### Task 8: backup and restore

**Files:**
- Modify: `core/pidroid-core/src/jsbuild/generations.rs` (`for_backup` and `check_archived` include `<data>/js/git`),
  `core/pidroid-core/src/export.rs` (the archive layout comment and entry)
- Test: the existing export/restore tests (`tests/export*.rs`)

**Interfaces:** the store is backed up whole (it holds only the shipped packs and the installed commits). On restore
under a different APK, the generation's `base_commit` differs from the manifest's `repo_commit`, and Task 6's replay
runs at the first start, as after an update.

- [ ] **Step 1: Failing test** `restore_under_a_newer_apk_replays_the_generation` (export with a generation installed,
  restore into a data dir whose base is another shipped commit: the change is carried over or reported as a conflict,
  never silently dropped).
- [ ] **Step 2:** Run; FAIL. **Step 3:** Implement. **Step 4:** Pass; the existing export tests pass.
- [ ] **Step 5:** Commit.

### Task 9: journeys, docs and close-out

**Files:**
- Modify: `ui/integration_test/app_test.dart` (`draftSourceEdit` → `commitSourceEdit`: the `edit` tool on
  `/files/repos/pidroid/runtime-js/<path>`, then the `git` tool's `add` and `commit`; journeys `edit_builtin` and
  `broken_edit` propose the commit), the agent docs that mention drafts (`runtime-js/test/agent-docs.test.mjs` names
  them), the spec's status line, `docs/agent-memory/` if anything was learned
- Tickets: close the plan's task tickets and `pid-lyji`; note the PR on `pid-qhj6` and close it in the last commit

- [ ] **Step 1:** Update the journeys and docs.
- [ ] **Step 2:** Full `scripts/test.sh` (with `ANDROID_HOME`, `ANDROID_NDK_HOME`).
- [ ] **Step 3:** Emulator: `UI_ONLY=set_key_boots,edit_builtin,broken_edit KEEP_GOING=1 scripts/emulator-selftest.sh ui`
  (check `docs/agent-memory/journey-subsets.md` for what those two depend on first); confirm `runcloud android list --json`
  prints `[]`.
- [ ] **Step 4:** Final whole-branch review on the most capable model; one fix wave.
- [ ] **Step 5:** Commit, push, open the PR.
