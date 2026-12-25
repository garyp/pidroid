# The source folder follows app updates: implementation plan

> For agentic workers: use superpowers:subagent-driven-development or superpowers:executing-plans, task by task.
> Steps are checkboxes. Ticket: `pid-rl03` (epic `pid-40lr`, 2.2.0).

**Goal:** After an app update, `/files/repos/pidroid` moves to the new version when the current branch holds nothing
of the user's. Otherwise the user and the on-device agent are told it is behind and how to catch up.

**Architecture:** A self-contained Rust module, `jsbuild/follow.rs`, runs once per shipped version at start, after
seeding and before reconciliation. It writes the new tree from Rust's own store, guarded by a journal. The agent
learns "behind" from a prompt section of `source-edit` that compares `HEAD` with a Rust-written resource file. No new
host function, so `INTERFACE_VERSION` stays 7.

**Tech stack:** Rust with gix =0.91.0, TypeScript with isomorphic-git 1.45.16 and Pi Durable 1.11.0.

## Global constraints

- Never lose or move: staged or unstaged edits, untracked files (also ones the new version would overwrite), ignored
  files, the user's commits, or any ref but the current branch.
- Offline: no network, account or token (owner decision 34).
- Lean core (owner decision 35): the logic is one module with a narrow interface; `agent.rs` only calls it.
- Data compatibility: 2.1.0 data opens unchanged. The one new file, `<data>/js/working-copy.json`, is optional when
  absent. No `JS_DATA_VERSION` or `INTERFACE_VERSION` bump. **Do not add a host function:** it changes
  `interface.pin`, and the bump would set aside every user's installed edits.
- Never run gix checkout, filters or hooks in the user's repository: its `config` and `.gitattributes` are written by
  the agent, and a configured filter runs a command. Blobs come from Rust's store and are written as raw bytes.
- Comments follow AGENTS.md "Code comments". No `docs/CHANGELOG.md` edit (release time only).

## Review changes (architecture and product review, 2026-12-25)

These are part of the plan; the sections below follow them.

1. **Stage before touching.** Every blob the move or its rollback places, the new and the old index and the branch ref
   are written to `follow.tmp` and synced before `moving` is recorded, so the live folder only sees renames and
   deletes (and the directories they need). A step that returns an error is rolled back in the same start; an
   injected error at each step leaves the folder all old or all new.
2. **"In a store pack" means "shipped"** only while nothing else writes packs there. `repo.rs`'s module comment states
   the rule, a comment and a test hold it, and `pid-nbhj` (store pruning) notes that it could repack users' commits.
3. The `applied` Inbox item asks for no git step by hand. When the source folder has the carried-over commits after
   `follow` (its `HEAD` is or descends from `refs/pidroid/rebased/<new>`; a missing ref means it does not): "PiDroid
   was updated, and your changes to its own code were carried over to the new version." Otherwise it goes on: "Your
   source folder (/files/repos/pidroid) doesn't have them on the new version yet; ask the assistant to bring it up to
   date. Your work will be kept." A folder at the new version without them, such as an untouched branch `follow` just
   moved, gets the longer text. `own-code.md` tells the agent where the carried-over commits are
   (`refs/pidroid/rebased/<new>`), in "Change the code" and "After a PiDroid update".
4. Only a `HEAD` under `refs/heads/` moves; any other symbolic `HEAD` is detached. `is_ancestor` returning `TooLarge`
   (or any error) means "not an ancestor": the folder is behind (`commits`), never an error.
5. `Why::Failed` is a failed write: retried at each start, at most one Inbox item per version, reason "PiDroid could
   not write to it". No move begins while storage is low (`disk_space::DiskSpace`):
   retried later, nothing recorded. A start never fails because of `follow`.
6. The `behind` body, without a tag name: "PiDroid itself is up to date, but your source folder
   (/files/repos/pidroid) still has the older version because {reason}. Ask the assistant to bring it up to date. Your
   work will be kept."
7. While reconciliation is deferred, the `behind` item is held: one update gives one item.
8. The prompt section is at most four short sentences: files there may be outdated; to only read, read from the
   `pidroid-base-*` tag without touching the folder; ask the user before changing the folder unless they asked for it;
   read `own-code.md` "After a PiDroid update" first. The steps are only in `own-code.md`, including: if
   `pidroid/rebased/<new>` exists, start there instead of cherry-picking again.

Also: `agent.rs` and `export.rs` use only `follow`, `is_current`, `owed_notice`, `clear_notice` and `RECORD_PATH` (`Plan`, `Why` and
`evaluate` are private, tested in `follow/tests.rs`); the gix-level helpers are in `git.rs` beside `files_under`;
`iso-fs.ts` takes only `envFs`, its types and `FsError` (`addKeepingSymlinks` stays, no re-export);
`pidroid-source.json` is a general fact about the app; no code comment relies on what an interface bump does to edits.

An index entry isomorphic-git rewrote is not a staged change: its `status` records the symlinks the repository ships
(`CLAUDE.md`, `.claude/skills/*`) as 100644 with the same content.

## Upstream, checked 2026-12-25

- gix 0.91.0 is the latest release (`https://crates.io/api/v1/crates/gix`). Its
  [crate-status.md](https://github.com/GitoxideLabs/gitoxide/blob/main/crate-status.md) lists "checkout, switch,
  restore and reset orchestration over refs, index and worktree mutation" and merge workflow orchestration as **not
  done**; `gix-worktree-state` does the initial checkout only. So gix has no safe fast-forward of an existing work
  tree, and the move is written here. Used from gix: `Repository::state()` (`src/repository/state.rs`, merge, rebase,
  cherry-pick, revert, bisect), `index_from_tree`, `index::File`, `odb::pack::index::File::lookup`.
- isomorphic-git 1.45.16 is the latest (npm registry). Its `merge({fastForwardOnly})` / `fastForward` need ancestry,
  which the phone lacks: each shipped commit is packed **without parents**. So no git tool can fast-forward from one
  version to the next; this is a branch reset to the new shipped commit, done only when that loses nothing.
- Its `checkout` without `force`
  ([src/commands/checkout.js](https://github.com/isomorphic-git/isomorphic-git/blob/main/src/commands/checkout.js))
  reports a conflict for modified files and colliding untracked files, but compares the work tree with the index, so
  a staged change the work tree still matches can be overwritten. The agent instructions therefore say: commit
  uncommitted work before switching, and never use `force`.

## Behaviour

"Behind" means: `HEAD` neither is nor descends from the installed version's shipped commit.

| Folder at start | Result |
| --- | --- |
| Up to date, or ahead of the new shipped commit | nothing |
| On a branch whose tip is a commit PiDroid shipped, index and tracked files equal it, nothing in the way | move |
| Tip is any other commit (user's, rebased, fetched) | behind: `commits` |
| Staged or unstaged change to a tracked file, conflicted or missing index | behind: `uncommitted` |
| Something exists where the new version adds a file (untracked or ignored) | behind: `in_the_way`, with paths |
| Detached `HEAD` | behind: `detached` |
| Merge, rebase, cherry-pick, revert or bisect in progress, or a `*.lock` file | behind: `busy` |
| Unborn branch | behind: `commits` |
| Symbolic `HEAD` outside `refs/heads/` | behind: `detached` |
| A write of the move fails | rolled back; behind: `failed`; retried at each start |
| Storage is low | nothing recorded; next start tries again |
| Not a repository Rust may write to | nothing (as today) |
| Store or working copy lacks the new commit (cut-off seed, full disk) | nothing; next start tries again |

Only the current branch ever moves. Untracked and ignored files that are not in the way stay where they are.

## Files

- Create `core/pidroid-core/src/jsbuild/follow.rs`: evaluation, journal, move, recovery, record.
- Create `core/pidroid-core/tests/source_follow.rs`; add `mod source_follow;` to `tests/integration.rs`.
- Modify `core/pidroid-core/src/jsbuild/git.rs`: the tree and blob reads `follow` needs.
- Modify `core/pidroid-core/src/jsbuild/{mod.rs,repo.rs}`: export the module; make the file helpers it reuses
  `pub(super)` (`write_atomic`, `create_new_file`, `is_real_dir`, `ensure_real_dir`, `add_tag`, `base_tag`).
- Modify `core/pidroid-core/src/agent.rs`: call `follow`, file the notice, write the resource file.
- Modify `core/pidroid-core/src/ui/inbox.rs`: the `behind` text.
- Modify `core/pidroid-core/src/export.rs`: a restore of files removes the record.
- Modify `core/pidroid-core/src/resources.rs`: `write_source_info`.
- Create `runtime-js/src/iso-fs.ts` (`envFs`, its types and `FsError`, moved from `builtins/git/fs.ts`).
- Modify `runtime-js/src/builtins/source-edit/index.ts`, `runtime-js/agent-docs/docs/own-code.md`,
  `runtime-js/test/source-edit.test.mjs`.
- Modify `docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md`.

Build once first: `cd runtime-js && npm ci && npm run build`. Rust commands run in `core/` (prefix `mise exec --`).

---

## Task 1: Evaluate the folder (no writes)

**Interfaces (produces):**

```rust
pub enum Why { Commits, Uncommitted, InTheWay(Vec<String>), Detached, Busy, Failed(String) }
pub enum Plan {
    Current,                                   // up to date or ahead
    Move { branch: gix::refs::FullName, from: ObjectId, to: ObjectId },
    Behind(Why),
    Skip,                                      // not a repository, or the new commit is not there yet
}
pub fn evaluate(root: &Path, work: &Path, to: ObjectId) -> io::Result<Plan>;
```

- [ ] **Step 1: failing tests** in `tests/source_follow.rs`. Make `base()` and `git()` in `source_repo.rs`
  `pub(crate)` and reuse them: `seed(old)`, mutate the copy with the `git` binary, `seed(new)`, evaluate. One test per
  row of the behaviour table. The `new` base changes `a.txt`, adds `n/added.txt`, deletes `gone.txt`. Cases that
  must be `Behind`/`Current`, by name:
  `untouched_main_moves`, `another_branch_at_a_shipped_commit_moves`, `two_versions_behind_still_moves`
  (seed v1, v2, v3), `own_commit_is_behind`, `ahead_of_new_is_current`, `unstaged_edit`, `staged_edit`,
  `staged_then_reverted_in_work_tree`, `deleted_tracked_file`, `untracked_elsewhere_still_moves`,
  `untracked_at_added_path`, `ignored_file_at_added_path` (via `.git/info/exclude`),
  `file_where_a_directory_is_needed`, `untracked_inside_a_directory_that_becomes_a_file`, `detached_head`,
  `merge_in_progress`, `conflicted_index`, `index_lock_present`, `orphan_branch`, `dirty_build_parent_tip`,
  `missing_working_copy_is_skip`, `store_without_new_commit_is_skip`.
  Each asserts the returned `Plan` and that a byte snapshot of the whole folder is unchanged.
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --features test-hooks --test integration source_follow`
  fails to compile (no `follow`).
- [ ] **Step 3: implement.** Order of checks:
  1. Same guard as `update_working_copy`: real directories, no `commondir`; `git::open_isolated`. Else `Skip`.
  2. `to` present in both the store and the copy, else `Skip`.
  3. `HEAD` commit equals `to`, or `git::is_ancestor(repo, to, head, 1000)`: `Current`.
  4. `repo.state().is_some()`, or `index.lock`, `HEAD.lock`, `packed-refs.lock` or the branch's `.lock`: `Busy`.
  5. `HEAD` is an id: `Detached`. Unborn: `Commits`.
  6. The tip is **shipped** iff it is in one of the store's pack indexes (`<store>/objects/pack/*.idx`,
     `index::File::lookup`). Shipped commits arrive only as packs; `git::import` writes loose objects. The user's
     tags are never consulted. If the store lacks the tip's tree (a dirty build's parent), treat as `Commits`.
  7. The user's index entries (path, id, mode, stage 0, no extra flags) equal `store.index_from_tree(tree(tip))`,
     else `Uncommitted`.
  8. Every tracked path is a regular file under real directories whose bytes hash to the tree's blob, else
     `Uncommitted`. Read the files; do not trust index stats. Submodule entries are skipped.
  9. Every path added by `to`: nothing exists at it, and no parent is a non-directory, except entries that are
     tracked at the tip and deleted by `to` (file to directory and back, checked recursively). Else
     `InTheWay(paths)`, at most 20 kept plus the count.
  Put a comment on the `lookup` rule and add a test `proposal_import_is_not_shipped`.
- [ ] **Step 4:** run the command again: PASS. **Step 5:** commit `Decide whether the source folder can move (pid-rl03)`.

## Task 2: Move, with a journal and recovery

**Interfaces (produces):**

```rust
#[derive(Serialize, Deserialize, Default)]
struct Record {                       // <data>/js/working-copy.json
    done: Option<String>,             // shipped commit already dealt with
    moving: Option<Moving>,           // { branch, from, to }
    behind: Option<Behind>,           // { base, why, paths, count }: the Inbox item still owed
}
pub fn follow(root: &Path, vfs_files: &Path, to: ObjectId) -> io::Result<()>;
pub fn owed_notice(root: &Path) -> Option<serde_json::Value>;   // the SourceUpdate detail
pub fn clear_notice(root: &Path);
pub fn is_current(vfs_files: &Path, rebased: &str) -> bool;     // for the `applied` item
pub(crate) const RECORD_PATH: &str;                             // restore sets the record aside
```

- [ ] **Step 1: failing tests.**
  - `move_updates_files_index_and_branch`: after `follow`, `git status --porcelain` is empty, `git rev-parse main`
    is the new commit, deleted files and their emptied directories are gone, untracked and ignored files are intact,
    other branches and tags unchanged, `pidroid-base-<old>` exists, `git fsck` is clean.
  - `symlink_entry_is_written_as_a_plain_file`.
  - `never_runs_configured_filters`: set `filter.x.smudge` to `touch <marker>` in `.git/config` plus
    `.git/info/attributes` `* filter=x`; after `follow` the marker does not exist.
  - `second_start_is_a_no_op` (snapshot with mtimes), and `user_returns_to_old_branch_is_not_moved_again`.
  - `behind_is_recorded_once`, `later_update_records_again`.
  - In `follow.rs` unit tests, `cut_at_every_step_then_restart`: the internal `apply` takes a
    `&mut dyn FnMut() -> io::Result<()>` called before each write; fail at step n for every n, rerun `follow`,
    assert the end state equals an uncut run.
  - `cut_then_user_edit_rolls_back`: cut midway, edit one changed file, rerun: files PiDroid had written are back to
    the old content, the user's edit stays, the branch is unmoved, `behind` is `uncommitted`.
  - `cut_then_another_update`: cut moving v1 to v2, start with v3: ends at v3.
- [ ] **Step 2:** run Task 1's command and `cargo nextest run -p pidroid-core --lib jsbuild::follow`: FAIL.
- [ ] **Step 3: implement.** `follow`:
  1. With no `moving`, remove `<data>/js/follow.tmp` (it is on the same file system as `/files`; no temp file ever
     appears in the work tree). With one, keep it: recovery reuses what was staged and so needs no free space.
  2. If `moving` is set, recover (below). If `done == to`, return.
  3. `evaluate`. `Skip`: return without recording. `Current`: `done = to`, `behind = None`. `Behind(why)`:
     `done = to`, `behind = Some`. `Move`: write `moving`, then apply.
  First everything is staged in `follow.tmp` and synced (Review change 1); then, by renames only: remove deleted
  files (then `remove_dir` on emptied parents, never recursive); write added and changed blobs
  (`check_component` on each name, each parent a real directory); add tag `pidroid-base-<from>` if missing; write the
  index (`index_from_tree(to)`, stats from the written files, written under `follow.tmp`, renamed over
  `.git/index`); write `.git/refs/heads/<branch>` after re-reading that it still names `from`; record
  `done = to`, `moving = None`.
  Recovery (`moving = {branch, from, to}`): a repository that cannot be opened, or any read that fails, keeps the
  journal for a later start. If the branch is `to`, finish the record. Unless `HEAD` names `branch`, the branch is
  `from`, and `from` and `to` are shipped, drop the journal without touching the folder: what is there is the user's.
  Else it may continue only if no operation is in progress, the index equals the tree of `from` or `to`, and each
  differing path holds the old or new content (absent counts for added and deleted paths). Then apply again, staging
  only what is still to be placed and reusing staged files whose hash matches. Otherwise roll back: each path holding
  the **new** content gets the old (added ones are removed), the index is restored if it equals `to`'s tree, then
  `moving = None`.
  An `io::Error` after `moving` is recorded rolls back at once, unless the branch already names `to`; a rollback that
  fails leaves the journal for the next start. When the record of a finished or rolled-back move cannot be written,
  the record file is deleted, so the move is never carried out again over later work. A bad record file is deleted.
- [ ] **Step 4:** both commands PASS. **Step 5:** commit `Move an untouched source folder to the new version (pid-rl03)`.

## Task 3: Start wiring, the Inbox item, restore

- [ ] **Step 1: failing tests.**
  - `ui/inbox.rs` `source_update_texts`: add one assertion per `why` (copy below); untrusted paths are cleaned.
  - `tests/source_follow.rs` `start_files_one_behind_item` (real `Agent::start` with
    `debug_skip_source_repo = false`, as `source_edit.rs` does; commit in the copy and rewrite the record's `done`
    to an older id); `reconcile_item_replaces_the_behind_item`; `moving_the_branch_leaves_the_replay_alone`
    (installed generation from commits on another branch while `main` moves: same outcome as
    `source_install.rs`'s reconcile test, and a pending proposal still installs).
  - `tests/export.rs` `restoring_files_forgets_the_source_folder_record`.
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --lib ui::inbox` and
  `cargo nextest run -p pidroid-core --features test-hooks --test integration -E 'test(source_follow) | test(export::)'`: FAIL.
- [ ] **Step 3: implement.**
  - `agent.rs`: after `seed_source_repository`, run `follow::follow` on a blocking thread (errors are logged, never
    fail the start). `reconcile_after_update` returns whether it filed an item. If not, file
    `NoticeKind::SourceUpdate` with `follow::owed_notice`. Call `clear_notice` after filing, or when reconciliation
    filed its own (it already says how to catch up).
  - `export.rs`: just before the restore's commit rename, when files are restored, the record moves into
    `.replaced/`, so the restored folder is evaluated; a restore rolled back puts it back (`datadir.rs`). The record is
    not in the export allowlist.
  - `inbox.rs`, `source_update_text`, new arm `Some("behind")`.
    Title: **Your PiDroid source folder is behind**. Body:
    "PiDroid itself is up to date, but your source folder (/files/repos/pidroid) still has the older version because
    {reason}. Ask the assistant to bring it up to date. Your work will be kept."
    Reasons: `commits` "your branch has commits of its own"; `uncommitted` "it has changes that are not committed";
    `in_the_way` "the new version would overwrite {list}" (`a, b and 3 more`); `detached` "no branch is checked
    out"; `busy` "a merge, rebase or other git operation is not finished"; `failed` "PiDroid could not write to it".
- [ ] **Step 4:** PASS. **Step 5:** commit `Tell the user when the source folder is behind (pid-rl03)`.

## Task 4: The agent can tell

- [ ] **Step 1: failing tests** in `runtime-js/test/source-edit.test.mjs`, with a real repository built by
  isomorphic-git in the test env: no section when `HEAD` is the base; none when `HEAD` descends from it; the section
  when `HEAD` is an unrelated parentless commit, and when detached on one; none when `/resources/pidroid-source.json`
  or the repository is missing; the section disappears after checking out the base. Rust: in `source_follow.rs`,
  `start_writes_the_source_info_resource`.
- [ ] **Step 2:** `cd runtime-js && node --test test/source-edit.test.mjs` (after `npm run build`): FAIL.
- [ ] **Step 3: implement.**
  - `resources::write_source_info(vfs_root, repo_commit)` writes `resources/pidroid-source.json`
    (`{"base":"<40 hex>"}`) atomically on every start, after `install_resources`.
  - `iso-fs.ts`: move `envFs`, its types and `FsError` out of `builtins/git/fs.ts`, so `source-edit` does not import
    another extension.
  - `source-edit`: `sections: [section("pidroid_source", render)]`, `render(input, context)` as the `tickets`
    section does (Pi Durable README "System Prompt"). Read the resource, `git.resolveRef("HEAD")`; equal: nothing;
    else `git.isDescendent({oid: head, ancestor: base, depth: 1000})` (it is false for equal ids); a thrown error
    counts as not descending and is not remembered. Memoize by `head + base`, so the shipped pack is read once, not on every request. Any
    other failure renders nothing.
  - Section text:
    > The PiDroid source in /files/repos/pidroid is older than the installed app, so files there may be outdated. To
    > only read the current code, read it from the tag pidroid-base-{12} without touching the folder. Ask the user
    > before changing the folder unless they asked you to. Before either, read "After a PiDroid update" in
    > /resources/docs/own-code.md.
  - Tool description: replace "rebase onto the newest `pidroid-base-*` tag" with "move your commits onto the newest
    `pidroid-base-*` tag (the `pidroid_source` note says when the folder is behind)".
  - `own-code.md` "After a PiDroid update", add first: "If your branch had nothing of yours, PiDroid moves it to the
    new version at first start. Otherwise the folder stays as it was, the Inbox says why, and you are told in your
    instructions that the folder is behind." Then how to read from the tag, and how to catch up: keep all of the user's
    work; commit uncommitted changes to a new branch (ask first); move untracked files that are in the way only with
    their consent; never `force`; if `pidroid/rebased/<new>` exists, start the branch there; else create it at the tag
    and cherry-pick the user's commits, oldest first. `merge` and `pull` cannot do this: the versions share no history
    on the phone.
- [ ] **Step 4:** `node --test test/source-edit.test.mjs test/git-fs.test.mjs test/agent-docs.test.mjs
  test/resources.test.mjs`, and `cargo nextest run -p pidroid-core --features test-hooks --test integration -E
  'test(source_follow) | test(interface_pin) | test(source_install)'`: PASS, with `interface.pin` untouched.
- [ ] **Step 5:** commit `Tell the agent when its source folder is behind (pid-rl03)`.

## Task 5: Design doc, upgrade check

- [ ] Update the design doc. Section 4 step 5 becomes: "**The user's branch** moves to `B2` only when it holds nothing
  of the user's (its tip is a shipped commit, index and tracked files match it, nothing is in the way, no operation
  in progress): `jsbuild/follow.rs`, journaled, writing blobs from Rust's store without gix checkout or filters.
  Otherwise it stays, the Inbox says why, and the agent's prompt says the folder is behind. Commits the user made are
  never moved." Replace **D6** with: "Rust moves the current branch at an update only when that loses nothing; the
  rebased chain still gets its own ref. (Revised 2026-12-25, owner; was: Rust never moves the user's branch.)" Also
  adjust section 1 "It is the user's" and section 2 "Rust checks out only in folders it created" (and `repo.rs`'s
  module comment, which says the same).
- [ ] Upgrade check on a run.cloud emulator (AGENTS.md; `runcloud` CLI): debug APK at `v2.1.0`, open it, then install
  this branch's debug APK over it. (a) untouched folder: at the new tag, clean, no item. (b) again from 2.1.0 with an
  edited file: unchanged, one item, and the agent's prompt carries the note; after asking the agent to catch up, the
  edit survives and the note is gone. In (a), before upgrading, the agent reads files and runs `git status` in the
  folder. Measure the time `follow` adds to the first start after the update and to a normal start (flag over 2 s). Stop the emulator. Screenshots go in
  the PR. The 2.1.0 data-dir fixture in `/mnt/project-files/fixtures-2.1.0/` has no source folder, so it cannot
  cover this; committing it is `pid-0v8l`'s work.
- [ ] `scripts/tk close pid-rl03`, commit, open the PR.

## Overlap with open PRs (2026-12-25)

| PR | Shared files | What to do |
| --- | --- | --- |
| #189 (`pid-gykd`) | `agent.rs` `reconcile_after_update`, `ui/inbox.rs` `source_update_text`, `reconcile.rs` | Real overlap. It adds a `unchecked` result and a status hub argument. Prefer landing after it: keep its argument, add the bool return and the `behind` arm. Its `unchecked` item also counts as "reconciliation filed an item". |
| #190 (`pid-cq8t`) | none (conversation UI, `ext/proposal.rs`, generated bridge) | No conflict; this plan does not touch the bridge. |
| #191 (`pid-bip3`) | none (trusted-card UI) | No conflict. |
| #187 | `repo.rs` (moves `rename_no_replace`), `ui/inbox.rs` tests | Trivial rebase. |
| #197 | `export.rs` | Re-check where `follow::forget` goes. |
| #198 | `ui/inbox.rs`, `builtins/git/index.ts` | Trivial; `git/fs.ts` keeps exporting `envFs`. |
| #195 | `agent.rs` | Trivial. |

## Decisions

1. **What is "nothing of the user's"?** The tip is a commit PiDroid shipped (found in Rust's own packs, so 2.1.0 data
   works with no migration), and index and tracked files equal it. An older upstream commit the user fetched is not
   counted: they are told instead.
2. **Uncommitted changes to files the update does not touch?** Not moved. Git would carry them, but a move that
   changes what their edits sit on is not worth the risk or the extra recovery states.
3. **Untracked files that are not in the way?** Move; they are left alone. Anything at an added path blocks, even with
   identical content.
4. **A branch the user switched to?** It moves if it too only points at a shipped commit; no work is on it, and the
   old version keeps its `pidroid-base-*` tag. Other branches never move.
5. **Retry later when it was blocked?** No. Once per shipped version, so the folder never changes at a random restart.
6. **Branch holding installed edits, already replayed to `pidroid/rebased/<new>`?** Not moved: those are the user's
   commits. Reconciliation's item covers it, so there is no second item.
7. **Item when the move succeeds?** None: nothing to do.
8. **How does the agent know?** A live prompt section, not a host function (that would bump the interface and set
   aside users' edits) and not a file in the repository (it would be an untracked file).
9. **Why not let isomorphic-git or gix do it?** Neither can: see Upstream. It must also work before any JS boots.
10. **Reflog?** Not written. The old commit stays reachable through its tag.
11. **Downgrade (debug builds)?** Same rule: an untouched folder follows the installed version either way.
12. **Tickets per task?** One PR, tracked by `pid-rl03`.
