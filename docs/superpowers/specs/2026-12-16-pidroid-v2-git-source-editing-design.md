# PiDroid v2: editing PiDroid's own JS through git (design)

Status: implemented on branch `claude/git-source-editing-1797407902`, 2026-12-16. Revises parts B, C and D of the Phase 7 design
(`docs/superpowers/specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md`); its parts A (the one loading path,
Rolldown, the bytecode cache), E and the security model stay. Epic `pid-qhj6`, design ticket `pid-lyji`. Plan:
`docs/superpowers/plans/2026-12-16-pidroid-v2-git-source-editing.md`.

## Intent

Simplify self-modification by reusing basic building blocks (git, branches, cherry-pick) in place of the custom
editing, parking and pull-request code Phase 7 built. The owner (2026-12-16): "Just trying to simplify where possible
and reuse basic building blocks instead of building lots of custom functionality."

**Principle (owner, 2026-12-16): self-modification works fully offline.** From the moment the app is installed, the
user can change PiDroid to fit their needs with no network, account or token. Pushing to an upstream repository and
tracking tickets are optional extensions to that workflow, never requirements of the core app, and self-modification
is core app functionality. Recorded as owner decision 34
(`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`) and in the README's Architecture section.

## Goals, non-goals, anti-goals

- **Goals:**
  - PiDroid's JS source is an ordinary git working copy on the phone, there from the first start, offline.
  - The agent edits it with the normal file tools and commits with the `git` built-in.
  - The user approves a commit (not a set of drafts) to run it; install, smoke tests and rollback stay as they are.
  - After an APK update, the user's commits are rebased onto the new version at boot, with no agent and no network.
    Only conflicts need the agent.
  - A pull request is an ordinary `git push` of a branch plus "open a pull request", both optional.
- **Non-goals:**
  - Installed (non-built-in) extensions keep their own pipeline (`ext/`) for now. Moving them to git is a possible
    follow-up, not part of this design.
  - Upgrading npm packages on the phone (still its own later phase).
  - Native layers (Rust, Kotlin, Flutter) still need an APK. The phone's repository contains them, so the agent can
    edit them and open a pull request, but only `runtime-js/src` can be installed on the phone.
- **Anti-goals:**
  - Any step of editing, approving, installing, rolling back or carrying edits across an update that needs the
    network, GitHub or a token.
  - A second, custom version-control model next to git (drafts, parked folders, a hand-built commit uploader).
  - Weakening the boundary: Rust still decides what runs, from content it reads and verifies itself.

## What exists today (recon 2026-12-16)

- The APK carries the base JS (`runtime-js/dist/base`: `src`, `build-config.json`, production `node_modules`, about
  19 MB unpacked) as an embedded archive, unpacked into `<data>/js/base/` (`core/pidroid-core/src/jsbuild/source.rs`).
- Editing: `edit_source` copies files into `/workspace/src-drafts`, `propose_source_change` snapshots the drafts
  (`jsbuild/proposal.rs`), the candidate pipeline builds and smoke-tests (`candidate.rs`), the card shows the diff
  (`card.rs`), install and rollback manage numbered generations (`install.rs`, `generations.rs`).
- APK updates: `jsbuild/reconcile.rs` keeps an overlay file only when its base file is unchanged, drops it when the new
  base equals it, and parks it otherwise, into `/workspace/src-parked/<build>/`. Any change to a file the user edited
  parks the whole file, even when the changes don't overlap.
- Pull requests: the `github` built-in builds a commit file by file through GitHub's REST Git Data API from Rust's
  export of the active generation (`jsbuild/export_overlay.rs`).
- The `git` built-in runs isomorphic-git 1.45.12 (the latest release, checked 2026-12-16) in the runtime. It has
  `clone`, `fetch`, `checkout`, `merge`, `findMergeBase` and `cherryPick` (`dryRun`, `noUpdateBranch`,
  `abortOnConflict: false` leaves conflict markers), but no `rebase`.
- The build commit is known at run time (`PIDROID_GIT_COMMIT`, `core/pidroid-core/build.rs`), with `-dirty` when the
  tree differed from it, or `unknown`.
- Size: the whole repository's tree at one commit is about 5.9 MB gzipped (1,434 files); `runtime-js` alone is
  0.65 MB. The dev APK is 143 MB.

## Approaches

The owner asked whether a different organization of the code would serve self-modification better, and whether the
APK should ship a git repository.

1. **Clone from GitHub on first use** (the first idea in conversation). Simple, real commit ids. Rejected: it needs the
   network and, for a private repository, a token, which breaks the offline principle.
2. **Ship a repository of `runtime-js` only** (a synthetic, subtree-style history). Small, but its commit ids differ
   from the real repository's, so pushing a change back needs a mapping layer: custom code again.
3. **Split the JS into its own repository** (say `garyp/pidroid-js`), pinned by the app repository. The phone's
   repository would be about 0.65 MB instead of 5.9 MB, and its pull requests touch only JS. Rejected for now: every
   change that crosses the core↔JS interface becomes two coordinated pull requests in two repositories, and CI must
   pin versions across them, which costs more than it saves at this size. It stays an option if the app repository
   grows large.
4. **Ship a one-commit (shallow) git repository of the whole monorepo at the build commit, in the APK.**
   *Recommended.* It works offline from the first start, its commit is the real upstream commit (so a push needs no
   mapping and a pull request is an ordinary branch), it costs about 6 MB in a 143 MB APK, and the agent can also read
   and edit the native code to open a pull request for low-level work (owner decision 26), though only the JS can be
   installed on the phone.

Within approach 4, the code organization stays as it is: `runtime-js/` is already self-contained (source, package
manifest, lockfile, build configuration). npm packages keep shipping beside the repository, as today, because they
are not in git.

## Design

### 1. The repository on the phone

- **What the APK ships.** The APK build writes a git pack of the build commit's full tree and its commit object, with
  the commit marked shallow (no parents), and embeds it with the base archive. Its default branch is `main`, at the
  build commit, and `origin` is set to `https://github.com/garyp/pidroid` (unused until the user pushes or fetches).
- **Builds without a clean commit** (owner, 2026-12-16: "just default to main"):
  - A `-dirty` build ships the build commit plus one commit on top of it, "Uncommitted changes in this build", whose
    tree matches what the APK runs. The shipped repository always matches the shipped JS.
  - An `unknown` build (no git at build time) ships the source as a single root commit with the same message.
  - When the user later pushes, a branch whose base the remote doesn't have is rebased onto `origin/main` first (the
    publishing step in section 5). The user can tell the agent to switch branches at any time.
- **Where it lives.** `/files/repos/pidroid`, where the `git` tool's clones go and where the conversation-folder
  picker looks, so a conversation can run in it. The first start unpacks the shipped pack there if the folder doesn't
  exist (a cheap file copy: the pack plus refs, `shallow` and a checkout of the tree). It is the user's: the user and
  the agent can commit, branch and reset as in any repository. An update moves its current branch only when that loses
  nothing of theirs (section 4). The VFS has no symlinks or file modes, so the
  checkout writes a symlink as a plain file holding its target and an executable as a plain file, and the working
  copy's config sets `core.symlinks` and `core.filemode` to false, as git does on such file systems. The index and
  every commit keep both modes; the `git` built-in's `add` keeps a staged symlink's mode as git does then.
- **The base commit.** The APK's base manifest records the shipped commit's id (the dirty or root commit for those
  builds), and Rust takes it only from there. Refs in the repository are conveniences for the agent and the user:
  each shipped build adds the tag `pidroid-base-<short id>`, but Rust never trusts a ref for a decision.
- **Who produces the pack.** The APK build script (beside `scripts/build-android-libs.sh`), not `build.rs`: it needs
  only the build commit's own objects, so a shallow CI clone works. A `-dirty` or `unknown` build writes its extra or
  root commit into a temporary repository, never the developer's.
- **Writes without prompts.** `/files` writes ask by default. The first start adds an always-allow write grant for
  `/files/repos/pidroid` (the user can revoke it in Settings), so offline editing isn't a stream of prompts.

### 2. Reading the repository in Rust

Rust keeps its own bare store of the shipped commits and the installed commits (`<data>/js/git`, written only by
Rust), and reads the user's repository only to import a proposed commit into it. The replay in section 4 runs in the
store, so it works even if the user deleted or broke the working copy.

Rust reads the repository with **gix** (gitoxide, 0.91.0, the most widely used pure-Rust git library; CLAUDE.md allows
it). Git objects are content-addressed, and Rust re-hashes each object it reads (gix does not verify on read), so a commit id is an
exact, immutable snapshot even though the repository sits in a folder the agent can write. Rust never runs the JS's
git, and the JS never writes Rust's state.

The repository is untrusted input. Rust opens it isolated: no config includes, no alternates, no hooks, no
system or user config, objects only from the repository's own object directory, and size limits on objects, trees
(entries and bytes per walk, since a tree can repeat one subtree many times) and the number of commits it walks.
A proposal walks every commit since the base against its parent, not only the tip, and the replay walks both sides
of each merge with the same caps before gix diffs them (gix's merge has no limit), so a commit too large to walk is
refused at proposal and fails a replay rather than exhausting memory.
Rust's store is Rust's own state: its `HEAD` and `config` are rewritten at every start and its `info/` removed, and
the replay's merges run only gix's built-in drivers, whatever a configuration says (gix runs a configured
`merge.<name>.driver` as a shell command). Ancestry is checked against the base commit id from the APK manifest, never against a
ref or tag.

### 3. Editing and approving

- **The agent** edits `runtime-js/src` in `/files/repos/pidroid` with the file tools and commits with the `git`
  built-in, on any branch.
- **`propose_source_change(ref?)`** (the `source-edit` built-in, reduced to this one tool) names a commit, by default
  the repository's `HEAD`. Rust resolves it, checks that the installed APK's base commit is an ancestor of it, and
  takes the commit's `runtime-js/src` as the candidate overlay: the files that differ from the base commit's, with
  `runtime-js/` stripped so overlay paths stay `src/...` and each file keeps its base hash. Only regular files count:
  a symlink, submodule or executable-bit change under `runtime-js/src` refuses the proposal. Changes outside
  `runtime-js/src` are allowed in the commit and ignored for install; the card says how many files there were.
- **Everything after that is unchanged:** the same path and size checks (`Overlay::validate`), candidate build, smoke
  suite, approval card and install. The card gains the commit id and the commit messages since the base. The pin is the
  commit id plus the overlay's hash.
- **Generations** stay Rust's own copies under `<data>/js/overlay/`, now recording the commit id they came from, so
  what runs never depends on the repository folder still being there or unchanged. Rollback is unchanged.
- **Removed:** `edit_source`, `/workspace/src-drafts`, `jsbuild/proposal.rs`'s draft snapshot, and the tool text about
  drafts and `.deleted` markers (a deletion is an ordinary `git rm`).

### 4. APK updates: rebase at boot

On the first start after an APK update brings a new base commit `B2` (the installed generation came from a commit
based on `B1`):

1. Rust adds the new APK's pack to the phone repository's objects and creates the tag `pidroid-base-<short id>`. It touches
   no branch and no working-tree file.
2. Before booting, in the first start's setup step that `jsbuild/reconcile.rs` runs today, Rust replays the
   installed generation's commits onto `B2` with gix, one cherry-pick per commit (`merge_trees` of the commit's parent
   tree, the new base and the commit's tree), stopping at the first conflict. The commits replayed
   are those reachable from the installed commit and not from `B1`, along first parents, oldest first, as
   `git rebase` does; a merge commit among them counts as a conflict (step 4). No agent, no network, no JS. A commit
   that becomes empty (it was upstreamed) is dropped.
3. **No conflict:** the result is a new commit chain on `B2`, stored under the ref `pidroid/rebased/<new>`. Rust builds
   and smoke-tests its `runtime-js/src` exactly as a proposal, and if it passes, installs it as a new generation with no
   new approval (owner, 2026-12-16: "Install without asking after a clean rebase") and boots it. The Inbox says the
   edits were carried over and, when the source folder does not have them, to ask the assistant to bring it up to date
   (`own-code.md` tells the agent about the ref). If the build or
   smoke test fails, the base runs alone and the Inbox says why, as a conflict would.
4. **Conflict:** the new base boots alone, the edits are kept on their old commits, and the Inbox item names the
   conflicting commit and files. From that item, the agent rebases the branch itself with isomorphic-git
   (`cherryPick` with `abortOnConflict: false`, resolving the markers), and the result goes through section 3 as a
   normal proposal.
5. **The user's branch** moves to `B2` only when it holds nothing of the user's: its tip is a shipped commit, the
   index and tracked files equal it, nothing is where the new version adds a file, and no git operation is under way.
   `jsbuild/follow.rs` does it, before step 2, once per shipped version: it stages the old and new blobs from Rust's
   store, records the move, and then only renames and deletes in the work tree, without gix checkout or filters (the
   folder's configuration is the agent's to write); a failed or cut-off move is finished or put back from what was
   staged, and a journal is dropped without touching the folder once `HEAD` has left its branch or the branch holds
   another commit. A commit is a
   shipped one when it is in one of the store's packs, which only seeding writes. Otherwise the folder stays, the Inbox
   says why (one item per update: the replay's, when there is one), and the agent's prompt says the folder is behind
   (`source-edit`, comparing `HEAD` with `/resources/pidroid-source.json`). Commits the user made are never moved; a
   proposal from a branch not based on the installed APK's base commit is refused.

An interface-version change does not refuse the overlay by itself: the commits are replayed, built and smoke-tested
as in any update, and set aside only if they conflict, fail that check, or name a host function this version no longer
has (the smoke suite answers host calls with stand-ins, so it does not notice one). Those names are listed in
`RETIRED_HOST_FUNCTIONS` (`core/pidroid-core/src/jsbuild/host_compat.rs`), which `tests/interface_pin.rs` keeps
complete against `tests/host_functions.txt`, every name a release has had. A function whose arguments or reply change
keeps passing this check, so give an incompatible one a new name. As in any update, an edited feature can pass the
check and still fail when used. Edits made for a newer interface version than the app's (a backup restored under an
older PiDroid) are set aside without a replay.

The rest of today's setup step stays as it is: the write order that lets a start cut off anywhere rerun cleanly, a
check that could not run (converter timeout, full disk) deferring to the next start without parking anything, and
the step never counting for the boot watchdog. Only its per-file rules change, to the replay above; they and
`/workspace/src-parked` are removed.

### 5. Publishing (optional)

- **Push:** the `git` built-in's `push`, with the user's sealed GitHub token (unchanged egress binding), as for any
  repository. Before pushing, a branch whose base commit the remote lacks is moved onto `origin/main`: fetch it, then
  cherry-pick the branch's own commits (those after the APK's base commit, which the agent can read from the tag)
  onto it. Cherry-pick needs only each commit's parent, not a merge base, so the shallow history is enough.
- **Pull request:** the `git` built-in's `push` already opens one with `args.pullRequest` (Phase 7b). The `github`
  built-in and `jsbuild/export_overlay.rs` are removed.
- None of this is needed for sections 1 to 4.

### 6. Backup

The backup carries the generations (unchanged) and Rust's store's objects and `shallow` file, shipped pack included:
a restore under another APK needs the old base's objects to replay onto the new one. Nothing else of the store is
backed up or restored; the restore writes Rust's own `HEAD` and `config`. The working copy is backed up with the rest of `/files`.
A restored generation whose base commit differs from the installed APK's goes through section 4, as after an update.
Version bump, no migration.

## Constraints

- Offline principle above: no step in sections 1 to 4 may touch the network.
- Pre-release data policy (CLAUDE.md): the JS data directory's version is bumped; overlays from the current layout are
  refused with the usual "delete the data dir" message. No migration.
- Rust is the only boundary: Rust reads commits itself (gix) and keeps its own copies of what it installs; the JS's
  git output is never trusted.
- Code comments, copy and dependency rules from CLAUDE.md. gix is a new Rust dependency (widely used); its Android
  cross-compile is checked first.

## Decisions for the owner's review

- **D1:** Ship the whole monorepo as a one-commit repository, not a JS-only or split repository (Approaches).
- **D2:** The repository lives in `/files/repos/pidroid` and is the user's ordinary working copy.
- **D3:** Rust reads git with gix; the agent uses isomorphic-git. Two implementations of one on-disk format, each where
  it fits: Rust needs a verified reader before any JS runs, and the agent already has isomorphic-git.
- **D4:** The boot rebase runs in Rust with gix (cherry-pick per commit), not in a JS runtime, so it needs no JS boot
  and never touches the working tree.
- **D5:** A clean boot rebase that passes the build and smoke test installs with no new approval (owner,
  2026-12-16).
- **D6:** Rust moves the current branch at an update only when that loses nothing; the rebased chain still gets its own
  ref. (Revised 2026-12-25, owner; was: Rust never moves the user's branch.)
- **D7:** Dirty and unknown builds ship a commit that matches what they run; publishing moves the branch onto
  `origin/main` by cherry-picking.
- **D8:** The first start grants always-allow writes on `/files/repos/pidroid`.
- **D9:** The `github` built-in goes; the `git` built-in's push opens pull requests. (Reversed for pull requests on
  2026-12-26: see `plans/2026-12-26-github-tool.md`.)
- **D10:** The rebase, build and smoke test run in the first start's setup step before booting, as reconciliation does
  today (owner, 2026-12-16); its cut-off safety, deferral and watchdog rules stay.

## Builder check (2026-12-16)

A builder read the design against the code. Its points and how each was settled:

- Refs in an agent-writable repository can't be trusted: Rust uses the manifest's base commit and opens the
  repository isolated (section 2).
- The manifest's base commit for dirty and unknown builds, and overlay paths: settled in sections 1 and 3.
- Symlinks and mode changes: refused (section 3).
- Tags keyed by version code collide on rebuilt debug builds: tags are keyed by commit id, and Rust ignores them.
- Boot-time cost and the watchdog: today's setup step already builds and smoke-tests before booting and is exempt
  from the watchdog; the replay runs there (D10).
- Merge commits in the history to replay: first-parent replay, a merge counts as a conflict (section 4).
- The shallow history has no merge base for rebasing onto `origin/main`: cherry-pick doesn't need one (section 5).
- Producing the pack in `build.rs` breaks source tarballs: the APK build script makes it (section 1).
- `/files` exists (`Mount::Files`, `core/pidroid-core/src/vfs/path.rs`), and Rust reads it under the VFS root.
- `push` with `pullRequest` already exists: D9.
- Write prompts: D8. Backup against another base: section 6.
- Auto-installing a clean rebase (D5) is the user's approved edits merged onto the new base, not the exact diff they
  approved: the owner chose to install it without asking.

## What's left to the builder

- The exact pack format and how the APK build produces it (`git pack-objects` on the build commit's objects).
- How the first start writes the working tree (gix checkout, or isomorphic-git `checkout` at first agent use).
- Which tool opens the pull request (section 5).
- The Inbox texts.

## Risks

1. **gix on Android:** cross-compiling gix with the merge feature for arm64 and x86_64; spike it first.
2. **Rebase correctness:** gix's tree merge must agree with git's on the cases that matter (renames, deletions,
   binary files). Test against real git in CI with a set of fixture histories.
3. **First-start cost:** writing a 1,434-file working tree on the first start; measure, and defer it to first use if
   slow.
4. **Branch drift:** the user's branch and the installed chain diverging after updates could confuse the agent; the
   Inbox texts and the proposal refusal must be clear.
