# Phase 7b: Git in the app — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The agent in the app can clone any git repo, branch, commit and push to a branch (with a GitHub PR) through
one deferred `git` tool that passes calls through to isomorphic-git, callable from code mode.

**Architecture:** A new built-in `runtime-js/src/builtins/git/` wraps isomorphic-git 1.45.12 with an `fs` adapter over
Pi Durable's `ExecutionEnv` and an `http` adapter over the runtime's `fetch` (so Rust egress, grants and cards apply).
Rust gains one thing: the GitHub token may go to `https://github.com` as Basic auth. A fast follow adds native SHA-1
and compression streams to the runtime.

**Tech Stack:** TypeScript (runtime-js, QuickJS), isomorphic-git 1.45.12, Pi Durable 1.8.0, Rust (pidroid-core egress,
core/runtime shims), Node test runner.

**Spec:** `docs/superpowers/specs/2026-12-14-pidroid-v2-git-and-tickets-design.md` ("Phase 7b", "Rust").

## Global Constraints

- Never use or commit a real token: `test-key` against loopback mocks only.
- Secrets never enter JS: JS only sends the placeholder `pidroid-secret:github-token`.
- isomorphic-git pinned exactly: `"isomorphic-git": "1.45.12"` in `runtime-js/package.json`.
- Owner changes during Task 4 (2026-12-14) supersede the task text below where they conflict: the tool takes `dir`
  (any folder, governed by the user's approval) instead of a repo name under `/files/repos/`; `op` is any
  isomorphic-git command (no allowlist); pushes to the default branch are allowed; force push and remote delete are
  allowed behind their own approval request. Review Focus 1 and 2 no longer apply. See the decisions doc.
- The tool is `deferred: true`; its results are JSON-safe (code mode reads them).
- Code comments follow `CLAUDE.md` "Code comments"; no backwards-compatibility code (`CLAUDE.md` "Pre-release data policy").
- Commit by explicit path; never stage `runtime-js/dist`. Close tickets in the commit that finishes them, id in the message.
- Tests per task are focused (`CLAUDE.md` "Testing cadence"); the full `scripts/test.sh` runs at phase end.

## Review Focus

1. A remote whose default branch is not `main` (e.g. `master`): the push guard reads the remote's `HEAD` symref, not a
   literal name. Test in Task 4.
2. `repo` values like `../x`, `/abs`, `""`, `A`: refused before any file access. Test in Task 4.
3. A clone that fails or is cancelled midway: the partial folder is removed, so a retry works. Test in Task 4.
4. Requests to hosts other than `https://github.com` carry no `authorization` placeholder (egress would refuse them).
   Test in Task 3.
5. Binary results (`readBlob`, `readObject`): returned as UTF-8 text when valid, else base64, and capped. Test in Task 4.

---

### Task 1: GitHub token as Basic auth on github.com (Rust)

**Files:**
- Modify: `core/pidroid-core/src/egress/secrets.rs` (substitution near L554; tests at the end)
- Modify: `core/pidroid-core/src/secrets/presets.rs` (`github_binding`, its test)
- Modify: the Settings copy for the GitHub token, wherever it says the token is for `api.github.com` (grep `api.github.com` in `ui/lib`), to say it is also used for git over `github.com`.

**Interfaces:**
- Produces: JS may send `authorization: Basic pidroid-secret:github-token` to `https://github.com`; egress sends
  `Basic base64("x-access-token:" + token)`. `Bearer` on `https://api.github.com` is unchanged.

- [ ] **Step 1: Tests** in `secrets.rs`: `basic_slot_sends_base64_user_and_secret` (binding with slot prefix `"Basic "`,
  value `test-key`: header becomes `Basic eC1hY2Nlc3MtdG9rZW46dGVzdC1rZXk=`); `bearer_slot_unchanged_beside_basic`;
  `basic_placeholder_to_other_origin_refused`. In `presets.rs`: `github_binding` has origins
  `["https://api.github.com", "https://github.com"]` and slots `authorization`/`"Bearer "` and `authorization`/`"Basic "`.
- [ ] **Step 2:** Run `cargo nextest run -p pidroid-core -E 'test(/basic_|github_binding/)'`; expect failures.
- [ ] **Step 3:** Implement: a slot whose prefix is `"Basic "` (exact, case-sensitive) substitutes
  `"Basic " + base64(GITHUB_BASIC_USER + ":" + secret)`, with `pub const GITHUB_BASIC_USER: &str = "x-access-token"`.
  Document the rule in the module doc. No new stored field: the sealed format stays as is (a token saved before this
  change keeps its old binding until the owner saves it again; say so in the commit message).
- [ ] **Step 4:** Re-run; expect PASS. Run `cargo nextest run -p pidroid-core -E 'test(/egress|secrets/)'`.
- [ ] **Step 5:** Commit (`pid-ba05` work; don't close it).

### Task 2: isomorphic-git in the bundle, and the `fs` adapter

**Files:**
- Modify: `runtime-js/package.json`, `runtime-js/package-lock.json` (add the pinned dependency)
- Create: `runtime-js/src/builtins/git/fs.ts`
- Test: `runtime-js/test/git-fs.test.mjs`

**Interfaces:**
- Produces: `export function envFs(env: ExecutionEnv, context: Context): { promises: IsoGitFsPromises }` where
  `IsoGitFsPromises` has `readFile(path, opts?)`, `writeFile(path, data, opts?)`, `unlink`, `readdir`, `mkdir`,
  `rmdir`, `stat`, `lstat`, `readlink`, `symlink`, `chmod`. Errors carry `code` `"ENOENT"`, `"EEXIST"`, `"ENOTDIR"`,
  `"ENOTEMPTY"` as isomorphic-git expects. `stat`/`lstat` return `{ type, mode, size, ino, mtimeMs, ctimeMs, uid, gid,
  dev, isFile(), isDirectory(), isSymbolicLink() }` with `mode` `0o100644` (files) / `0o40000` (dirs). `readlink`,
  `symlink` reject with `code: "ENOTSUP"`; `chmod` resolves doing nothing.

- [ ] **Step 1:** Add the dependency; `npm run build`. If the bundle check refuses a module isomorphic-git needs (Node
  builtins, `Buffer`), fix it with the existing shims (`src/node-shims/`, `buffer-inject.ts`), not by patching the
  package. Record the bundle size delta (`scripts/bundle-size.mjs`) in the report; if a size budget fails, raise it with
  the measured number and say so.
- [ ] **Step 2: Tests** over an in-memory `ExecutionEnv` (use Pi Durable's test env if it has one, else the one other
  tests use): round-trip text and binary files; `readFile` with `{ encoding: "utf8" }` returns a string;
  missing file → `ENOENT`; `mkdir` on existing → `EEXIST`; `rmdir` non-empty → `ENOTEMPTY`; `stat` modes; then
  isomorphic-git `init`, `add`, `commit`, `log` over `envFs` give one commit.
- [ ] **Step 3:** Implement `fs.ts`. Run `node --test test/git-fs.test.mjs` and `npm run typecheck`; expect PASS.
- [ ] **Step 4:** Commit.

### Task 3: the `http` adapter and a loopback git server fixture

**Files:**
- Create: `runtime-js/src/builtins/git/http.ts`
- Create: `runtime-js/test/fixtures/git-server.mjs`
- Test: `runtime-js/test/git-http.test.mjs`

**Interfaces:**
- Produces: `export function fetchHttp(signal: AbortSignal): { request(req: GitHttpRequest): Promise<GitHttpResponse> }`
  in isomorphic-git's `http` shape (`url`, `method`, `headers`, `body` async iterable of `Uint8Array`; response
  `url`, `method`, `statusCode`, `statusMessage`, `headers`, `body` async iterable). For URLs whose origin is exactly
  `https://github.com` it sets `authorization: Basic pidroid-secret:github-token`; for any other origin it sends no
  `authorization` header (and drops one isomorphic-git adds).
- Produces: `startGitServer({ repos }): Promise<{ url: string, close(): Promise<void>, refs(repo): Promise<Map> }>`, a
  loopback HTTP server running `git http-backend` (CGI) over bare repos in a temp dir, with `receive-pack` on.

- [ ] **Step 1: Tests:** clone the fixture over `fetchHttp` with Node `fs` into a temp dir; commit; push a branch; the
  fixture's refs show it. The fixture sees no `authorization` header (Review Focus 4). A `github.com` URL gets the
  Basic placeholder (check the request object, no network). An aborted signal rejects the request.
- [ ] **Step 2:** Implement; collect the request body into one `Uint8Array` before `fetch` (the runtime's `fetch`
  takes a whole body). Run `node --test test/git-http.test.mjs`; expect PASS.
- [ ] **Step 3:** Commit.

### Task 4: the `git` tool

**Files:**
- Create: `runtime-js/src/builtins/git/index.ts`, `runtime-js/src/builtins/git/package.json`
- Modify: `runtime-js/src/builtins/github/index.ts` (export the pull-request REST call for reuse)
- Modify: whatever lists built-ins or documents tools (`agent-docs`, docs pages) when their tests ask for the new one
- Test: `runtime-js/test/git.test.mjs`

**Interfaces:**
- Consumes: `envFs` (Task 2), `fetchHttp` (Task 3).
- Produces: tool `git`, `deferred: true`, `replay: "unsafe"`, parameters `{ op: string, repo: string, args?: object }`.
  - `op` in an allowlist: `clone, fetch, pull, fastForward, merge, cherryPick, commit, add, remove, status,
    statusMatrix, branch, checkout, push, log, listBranches, listRemotes, resolveRef, currentBranch, readBlob,
    findMergeBase, isDescendent, deleteBranch`.
  - The tool supplies `fs`, `http`, `dir` (`/files/repos/<repo>`), `cache`, `onProgress` (tool progress), and for
    `commit`/`merge`/`cherryPick` an `author`/`committer` of `{ name: "PiDroid agent", email: "agent@pidroid.invalid" }`
    unless `args.author` is given. Args keys `fs`, `http`, `dir`, `gitdir`, `onAuth` from the caller are refused.
  - `clone` refuses an existing folder and removes its partial folder on failure; default `singleBranch: true`, `depth: 1`.
  - `push` refuses `force: true` and a target ref equal to the remote's default branch (read from the remote's `HEAD`
    symref via `getRemoteInfo`, falling back to `main`). `args.pullRequest: { title, body? }` opens a PR to the default
    branch when the remote is `https://github.com/<owner>/<repo>(.git)`.
  - Results: isomorphic-git's return value as JSON; `Uint8Array` becomes `{ text }` if valid UTF-8 else `{ base64 }`;
    output capped at 256 KiB with a note.
  - Capabilities: `fs` write under `/files/repos/<repo>` and `net` to the remote's origin, declared as other built-ins do
    (`declareCapabilities`, `src/approvals.ts`; see `source-edit` and `github`).
  - Description: lists the ops, links `https://isomorphic-git.org/docs/en/alphabetic`, and says how to rebase
    (`fetch`, then `cherryPick` each local commit onto the fetched base, then move the branch).
- [ ] **Step 1: Tests** with the fake host and the fixture: clone → branch → write a file → `add` → `commit` → `push`
  lands the branch; `push` to `main` refused; `push` to `master` refused when the fixture's default is `master`
  (Review Focus 1); `force` refused; bad `repo` values refused (Review Focus 2); a clone of a missing repo leaves no
  folder (Review Focus 3); `readBlob` of a binary file returns base64 (Review Focus 5); unknown `op` refused; the tool
  is deferred.
- [ ] **Step 2:** Implement. Run `node --test test/git.test.mjs` plus any docs/derived tests that list built-ins, and
  `npm run typecheck`; expect PASS.
- [ ] **Step 3:** Commit.

### Task 5: in QuickJS, and the tickets skill note

**Files:**
- Test: a Rust test beside the one that runs `open_pull_request` against a loopback mock (find it with
  `git grep -n open_pull_request core/pidroid-core/tests`), e.g. `core/pidroid-core/tests/git_tool.rs`
- Modify: `.agents/skills/tickets/SKILL.md` (a short "Without `scripts/tk`" section)

- [ ] **Step 1: Test** `git_clone_commit_push_in_the_runtime`: the real bundle in the runtime clones a loopback
  fixture repo (a few hundred files, about the size of `runtime-js/src`), commits, pushes a branch; print one line
  `git timing: clone <ms> ms, push <ms> ms` (not a gate). Mirror the existing loopback-mock test's setup for grants.
- [ ] **Step 2:** Run it; expect PASS; put the timing line in the report.
- [ ] **Step 3:** Skill note: in the PiDroid app there is no `scripts/tk`; until the tickets tools exist, clone the repo
  with the `git` tool, edit `.tickets/*.md` following this skill's format (id `<prefix>-` + 4 random `[0-9a-z]`,
  `created` in UTC `YYYY-MM-DDTHH:MM:SSZ`), list ready tickets with a code mode script that reads the frontmatter,
  then commit and push a branch with a PR.
- [ ] **Step 4:** Commit.

### Task 6: native SHA-1 and compression streams (fast follow, `pid-j3z4`)

**Files:**
- Modify: `core/runtime/src/shims/globals.js` (`crypto.subtle.digest`, new `CompressionStream`/`DecompressionStream`)
- Modify: the Rust side that serves `N.sha` and any new native call (find with `git grep -n '"sha"\|fn sha' core/runtime/src`)
- Test: the runtime's shim tests (where `digest` is tested today)

- [ ] **Step 1: Tests:** `digest("SHA-1", "abc")` = `a9993e364706816aba3e25717850c26c9cd0d89d`;
  `CompressionStream`/`DecompressionStream` round-trip for `deflate`, `deflate-raw`, `gzip`; a known zlib vector
  decompresses; an unknown format throws `TypeError`.
- [ ] **Step 2:** Implement with a widely used Rust crate already in the tree if any (`flate2`, `sha1`/`sha1_smol`);
  otherwise add the standard one (Global: widely used crates are fine).
- [ ] **Step 3:** Re-run Task 5's test; put the before/after timing in the report. Commit, closing `pid-j3z4`.

### Phase end

- Full `scripts/test.sh` (with the PATH in `CLAUDE.md` "Testing cadence"); existing emulator journeys only, plus a
  boot check that `git` is listed as deferred. Close `pid-059p` and `pid-ba05` in the last commit, with a note naming
  the PR. Record decisions in `docs/superpowers/decisions/2026-12-14-phase7b-decisions.md`.
