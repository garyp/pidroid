# Pull request groundwork Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the parts of "Create pull request" that need no extension handler: the reserved job root, the rebase onto a fetched tip, and the assistant's guidance to rebase before its own pull requests.

**Architecture:** One rule in `broker/job.rs` closes `/workspace/.jobs` to everything but a job's own lease. A new `jsbuild/publish.rs` cherry-picks a version's commits onto a fetched upstream tip in a scratch repository, sharing the pick loop with `reconcile.rs` and the comparison with `history.rs`. The assistant path is guidance only.

**Tech Stack:** Rust (gix 0.91), isomorphic-git 1.46.0 through the `git` tool, Node test runner.

**Spec:** `docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md` sections 5.4, 5.9 and 7 (PRs 1 to 3).

## Global Constraints

- The reserved root is `/workspace/.jobs`: only a job's own lease reaches its own folder; no grant or other lease reaches anything under it.
- The core names no extension and no forge. No new host function, verb, grant kind or dependency.
- A fetched repository is untrusted: open with `git::open_isolated` after `repo::own_store`, read with verified, capped readers, write only plain files into real directories.
- Nothing is added to Rust's source store (`<data>/js/git`) by a rebase.
- Each task is one PR on its own `claude/` branch, checked with `scripts/pr-checks.sh`. PR 1 and PR 2 list their part under "New surface".
- Comments describe the code as it is (CLAUDE.md, "Code comments").

## Review Focus

1. A conversation with an Always grant on `/workspace` lists or watches `/workspace` recursively: nothing under `.jobs` appears.
2. A conversation renames or removes `/workspace/.jobs` or a job's folder: refused, with no card.
3. The new upstream already has one of two commits: reported as changed, never sent as "same".
4. A fetch cut off part way leaves no `refs/remotes/origin/main` or a missing object: an error in words, nothing written.
5. The branch name is edited to `../x` or `a..b`: refused before anything is written.

---

### Task 1: The reserved root for user-job folders (PR 1)

**Files:**
- Modify: `core/pidroid-core/src/broker/job.rs` (rule and tests), `broker/mod.rs` (`evaluate`, re-export), `vfs/list.rs`, `vfs/watch.rs`, `agent.rs` (start-up sweep, beside the `FETCH_DIR` removal)

**Interfaces:**
- Produces: `pub const JOB_ROOT: &str = "/workspace/.jobs";` and `pub(crate) fn under_job_root(req: &Request) -> bool` (the root itself and everything below, `fs` requests only). A job's folder is `format!("{JOB_ROOT}/{random hex}")` passed to `JobScope::new`.

- [ ] **Step 1: Write the failing tests** in `job.rs`

```rust
#[test]
fn only_a_jobs_own_lease_reaches_its_folder() {
    let (_dir, b) = broker();
    let ws = Request::fs(path::Verb::Write, "/workspace").unwrap();
    let mut allow = grant(&ws, crate::broker::Mode::Allow);
    allow.matching = path::Match::Prefix;
    b.admin().set(allow).unwrap();
    let inside = |verb, p: &str| Request::fs(verb, p).unwrap();
    let mine = format!("{JOB_ROOT}/1/a");
    let job_in = |n: &str| {
        JobScope::new(&[], &format!("{JOB_ROOT}/{n}"), false).unwrap()
    };
    let refused = |lease: Option<&str>| {
        for verb in [path::Verb::Read, path::Verb::Write] {
            assert!(b.authorize(&inside(verb, &mine), None, lease).is_err());
            assert_eq!(b.check(&inside(verb, &mine), lease), crate::broker::Mode::Deny);
        }
        assert!(b.authorize(&inside(path::Verb::Read, JOB_ROOT), None, lease).is_err());
        let taken = Request::fs_contents(path::Verb::Write, JOB_ROOT).unwrap();
        assert!(b.authorize(&taken, None, lease).is_err());
    };
    let first = b.user_job(job_in("1")).unwrap();
    let other = b.user_job(job_in("2")).unwrap();
    assert!(b.authorize(&inside(path::Verb::Write, &mine), None, Some(first.lease())).is_ok());
    refused(None);
    refused(Some(other.lease()));
    drop(first);
    // Between the first job's end and a second job over the same folder.
    refused(None);
    let second = b.user_job(job_in("1")).unwrap();
    assert!(b.authorize(&inside(path::Verb::Write, &mine), None, Some(second.lease())).is_ok());
    assert!(b.authorize(&inside(path::Verb::Write, "/workspace/a"), None, None).is_ok());
}
```

Add `the_gate_refuses_the_job_root_without_a_card`: `b.gate(..)` of a write under `JOB_ROOT` (arguments as the gate tests in `approvals.rs` pass them) gives `GateVerdict::Deny`, and `b.pending()` is empty. In `vfs/list.rs` add `a_recursive_list_skips_the_job_root` and in `vfs/watch.rs` `a_watch_skips_the_job_root`, each with a file at `workspace/.jobs/1/secret` and hidden entries on: no returned path starts with `.jobs/`.

- [ ] **Step 2:** `cargo nextest run -p pidroid-core -E 'test(job_root) | test(jobs_own_lease)'`: FAIL.
- [ ] **Step 3: Implement.** `Broker::evaluate` returns `(Mode::Deny, None)` for `under_job_root(req)` (every non-job decision and the gate go through it). `decide_job` returns `Ok` without calling `evaluate` when `job.allows(req)` and `under_job_root(req)`. The list walk and the watch walk and native watch set skip the root. The start-up sweep removes `<vfs root>/workspace/.jobs`.
- [ ] **Step 4:** Run the Step 2 command and `cargo nextest run -p pidroid-core -E 'test(broker::) | test(vfs::)'`: PASS.
- [ ] **Step 5: Commit** `Reserve a root for user-job folders (pid-ye08)`.

### Task 2: Rebase a version onto a fetched tip (PR 2)

**Files:**
- Create: `core/pidroid-core/src/jsbuild/publish.rs`
- Modify: `jsbuild/mod.rs` (`pub mod publish;`), `jsbuild/reconcile.rs` (extract the loop), `jsbuild/history.rs` (`Source`, `differing` visible in `jsbuild`), `jsbuild/repo.rs` (`skeleton`, `add_loose_object`, `add_ref` to `pub(super)`)

**Interfaces:**
- Produces in `reconcile.rs`:
  `pub(super) fn pick_chain(repo: &gix::Repository, chain: &[ObjectId], onto: ObjectId) -> Result<Picks, PickStop>`, with `Picks { commits: Vec<ObjectId>, picks: Vec<(ObjectId, Option<ObjectId>)> }` and `enum PickStop { Conflict { commit: ObjectId, paths: Vec<String> }, Merge(ObjectId), Git(GitError) }`. `replay` uses it.
- Produces in `publish.rs`:

```rust
pub struct Rebased {
    /// New commits, parents first.
    pub commits: Vec<ObjectId>,
    /// Commits of the version that upstream already has.
    pub dropped: Vec<ObjectId>,
    pub onto: ObjectId,
}
pub enum Rebase {
    Same(Rebased),
    Changed(Rebased),
    AlreadyUpstream,
    Conflict { commit: ObjectId, subject: String, paths: Vec<String> },
}
/// `store`: Rust's source store. `fetched`: the bare repository a publisher fetched into.
/// `scratch`: an empty folder, which holds the new commits afterwards.
pub fn rebase(store: &Path, base: &str, tip: &str, fetched: &Path, scratch: &Path) -> Result<Rebase, String>;
/// Writes `rebased` and `refs/heads/<branch>` into `fetched`.
pub fn write_branch(fetched: &Path, scratch: &Path, rebased: &Rebased, branch: &str) -> Result<(), String>;
```

- [ ] **Step 1: Write the failing tests** in `publish.rs`, with `git` CLI fixtures as `git.rs` tests use: a `store` repository holding the base and the version's commits, an `upstream` that moves on, and `fetched` as `git clone --bare --depth 1 file://<upstream>` with its tip copied to `refs/remotes/origin/main`.

| Test | Setup | Asserts |
|---|---|---|
| `same_lines_are_reported_as_same` | upstream edits another line of the same file, over 20 commits | `Same`, one commit, parent is upstream's tip |
| `files_outside_the_source_are_carried` | the commit adds `.tickets/x.md` | the file is in the new tip's tree |
| `a_partly_upstreamed_commit_is_changed` | upstream already has one of the commit's two edited lines | `Changed` |
| `a_dropped_commit_is_changed` | two commits, upstream has the first | `Changed`, `dropped == [first]` |
| `everything_upstream_already` | upstream has the change | `AlreadyUpstream` |
| `a_clash_names_the_files` | same line edited differently | `Conflict`, `paths == ["a.ts"]` |
| `a_merge_commit_is_refused` | the chain holds a merge | `Conflict` |
| `no_fetched_tip_is_an_error` | ref absent | `Err` |
| `a_corrupt_or_redirected_repository_is_refused` | a wrong loose object; `objects/info/alternates` | `Err` |
| `the_store_is_not_written` | a `Same` run | the store's object count is unchanged |
| `write_branch_gives_git_a_pushable_branch` | branch `pidroid/x-abc123` | `git -C fetched rev-parse` gives the tip, `git log` reads it; a second call succeeds |
| `a_bad_branch_name_is_refused` | `../x`, `a..b` | `Err`, `fetched` unchanged |

- [ ] **Step 2:** `cargo nextest run -p pidroid-core -E 'test(publish::)'`: FAIL to compile.
- [ ] **Step 3: Extract `pick_chain`** and run `cargo nextest run -p pidroid-core -E 'test(reconcile)'`: PASS, unchanged behaviour. Commit.
- [ ] **Step 4: Implement `rebase`.** `repo::own_store(fetched)`, then open both isolated. The tip is `repo::ref_value(fetched, &["remotes", "origin"], "main")`. Initialize `scratch` with `repo::skeleton(scratch, true)`; copy into it, as loose objects, `git::missing_objects` of `[base]` and the chain (`git::first_parent_chain`) from the store, then of `[onto]` from `fetched`, each with `ImportCaps::default()`. `pick_chain` in `scratch`. `Same` when nothing is dropped and `Source::differing(old, new)` is empty for every pick.
- [ ] **Step 5: Implement `write_branch`.** Validate with `gix::refs::FullName::try_from(format!("refs/heads/{branch}"))`; objects first (`missing_objects` against `fetched`, `repo::add_loose_object`), then the ref (`repo::add_ref`, each directory through `repo::ensure_real_dir`); an existing ref at the same commit is success, at another an error.
- [ ] **Step 6:** Run Step 2's command: PASS. Commit `Rebase a version's commits onto a fetched upstream tip (pid-sfgm)`.

### Task 3: The assistant rebases before its pull requests (PR 3)

**Files:**
- Modify: `runtime-js/agent-docs/docs/own-code.md` ("Keep the source change in its own commit", "Send the changes to git", the "Pushing needs" limit), `runtime-js/src/builtins/git/index.ts` (the push sentence of the tool description)
- Test: `runtime-js/test/agent-docs.test.mjs`

- [ ] **Step 1: Write the failing test**

```js
test("own_code_pull_requests_start_from_upstream_main", () => {
  const page = fs.readFileSync("agent-docs/docs/own-code.md", "utf8");
  const start = page.indexOf("\n## Send the changes to git\n");
  const send = page.slice(start, page.indexOf("\n## ", start + 1));
  for (const words of ["Always", "depth: 1", "cherryPick", "refs/remotes/origin/HEAD", "push nothing", "merge-upstream"]) {
    assert.ok(send.includes(words), words);
  }
  assert.ok(!send.includes("When it lacks it"));
});
```

- [ ] **Step 2:** `cd runtime-js && npm run build && node --test test/agent-docs.test.mjs`: FAIL.
- [ ] **Step 3: Rewrite the section** to these steps, keeping the `github` tool paragraph:
  1. Always, however new the installed version: `fetch` `{url, remote: "origin", ref: "main", remoteRef: "main", singleBranch: true, depth: 1, tags: false}` (about 12 MB).
  2. `writeRef` `{ref: "refs/remotes/origin/HEAD", value: "refs/remotes/origin/main", symbolic: true, force: true}`, or the push uploads the whole tree.
  3. `branch` at the fetched commit, `checkout` it, and `cherryPick` onto it, oldest first, only the commits your branch has after the `pidroid-base-*` tag it starts from. Then commit the ticket and test there.
  4. On a conflict: `abortMerge`, tell the user which files clash, and push nothing until they have agreed a resolution. If the result's added or removed lines differ from what is installed, show the user before pushing. If `main` already has the change, say so and stop.
  5. Push, then open the pull request. A fork must first be brought up to date (GitHub's `merge-upstream`, "Sync fork" on the site), or the push is rejected.

  The tool description's sentence becomes: "Before a pull request from PiDroid's own source folder, rebase onto upstream `main` as its own-code guide says." Installing a change stays on the installed source; "Change the code" is untouched.
- [ ] **Step 4:** Run Step 2's command and `node --test test/resources.test.mjs test/source-edit.test.mjs test/git-fs.test.mjs`: PASS.
- [ ] **Step 5: Emulator check** against the mock GitHub server (`docs/agent-memory/runcloud-tunnel.md`), scripting the calls of Step 3 with the mock model: the upload is a few KB, not megabytes, with `main` unmoved; a clashing `main` leaves nothing pushed. If the `git` tool uploads everything anyway, stop and fix the guidance or the tool before merging.
- [ ] **Step 6:** Note on pid-sfgm that the assistant path is done and the button remains. Commit `Base the assistant's pull requests on current upstream main (pid-sfgm)`.
