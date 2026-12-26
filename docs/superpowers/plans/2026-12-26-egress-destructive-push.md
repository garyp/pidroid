# Destructive Git Pushes in Rust Egress Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rust sends a git push that deletes or overwrites a branch or tag only when a card for exactly that was allowed.

**Architecture:** Egress reads the ref commands of every git receive-pack request it is about to send. It treats a delete, a tag change, and an update it cannot prove to be a fast-forward as destructive, and asks the broker for one marked request naming those refs. The git tool declares that same request up front, so its card is Rust's own account of what Rust then checks.

**Tech Stack:** Rust (`flate2`, `sha1`, `sha2`, all already in the workspace), isomorphic-git 1.45.16 (the latest published version, `npm view`, 2026-12-26).

**Spec:** `.tickets/pid-tdtg.md`, `.tickets/pid-mdii.md`; architecture spec §7.3; owner decisions 13, 14 and 36.

## What upstream says

- `gitprotocol-pack` ("Reference Update Request"): a push is `*shallow (command-list | push-cert)`, a flush, then a
  packfile. A command is `old-id SP new-id SP name`; a zero new-id deletes, a zero old-id creates. Nothing in it says
  "force". The server checks that each ref is still at the old-id (git's `builtin/receive-pack.c`,
  `ref_transaction_update(..., new_oid, old_oid, ...)`), so a false old-id, or a false "create", is refused there.
- `gitprotocol-http`: `POST $GIT_URL/git-receive-pack`, `Content-Type: application/x-git-receive-pack-request`.
  `http-backend.c` also inflates a `Content-Encoding: gzip` body.
- `gitformat-pack`: a pack holds the commits the server lacks, so its commits often link the new tip to the old one.
- isomorphic-git's `push` refuses a non-fast-forward or an existing tag without `force`, packs whole (undeltified)
  objects, and calls `onPrePush` with both object ids before it sends anything.

## What Rust can decide

| Command | Rust's finding |
|---|---|
| new-id zero | deletes |
| old-id zero, or old-id = new-id | harmless |
| any other change of `refs/tags/…` | overwrites (git itself needs `--force` for it) |
| any other change | harmless when commits prove new-id descends from old-id; else overwrites |

An object id is the hash of the commit, parents included, so a chain of commits that hash correctly from new-id back
to old-id is proof whoever supplies it. Rust takes commits from two places:

1. the undeltified commits in the pack: enough for "commit, then push", from any extension, unchanged;
2. the header `x-pidroid-git-ancestry` (base64 of whole commit objects), never sent on. The pack cannot prove a
   fast-forward onto commits the remote already has (push a branch, merge it into `main`, push `main`: the pack is
   empty). The git tool sends the chain, so such a push asks no more than before.

## Alternatives considered

| Design | Why not |
|---|---|
| Ask for every update the pack does not prove | Ordinary merges to `main` would start asking |
| Trust the tool's word that a push is not forced | JavaScript is untrusted |
| Rust fetches the history from the remote | A second git client in egress, and a request nobody asked for |
| Add the chain to the pack | Duplicate objects in a pack, and rewriting the pack in JavaScript |

## Global Constraints

- Ordinary fast-forward pushes ask no more than today.
- 2.2.0's saved grants (`match_kind` `marked` at `<repository>/force-push`) keep covering these pushes; no schema change.
- A receive-pack body Rust cannot read (compressed, signed, malformed) is refused.
- Commit messages name the ticket. Comments describe the code as it is.

## Review Focus

- A fast-forward onto commits the remote already has: no card.
- A gzip body, an escaped or renamed path, a redirect: no bypass.
- A pack crafted to inflate without end, or a commit whose message holds a `parent` line: not proof, bounded work.
- An answered force card and a request that deletes instead: asks again.
- A 2.2.0 card still waiting after the update: its answer does not cover the push; the call asks again.

---

### Task 1: The request says what a push does

**Files:** Modify `core/pidroid-core/src/broker/request.rs`, `broker/card.rs`, `ui/inbox.rs`, `ext/manifest.rs`.

**Interfaces (produces):**
- A marked `net` `POST` whose path ends `/force-push` may carry `push`: 1 to 20 `{"op": "delete" | "force", "ref": "refs/…"}`,
  sorted, no duplicate, each ref a card-safe git ref name of at most 300 characters. It carries no `pages`, `covers` or query.
- `Request::git_push(repo: &Url, changes: Vec<RefChange>) -> Result<Request, RequestError>`; `Request::push() -> Vec<RefChange>`;
  `Request::force_push_repo() -> Option<String>` (any marked, pageless request at `…/force-push`).

- [x] Tests: `a_push_request_names_its_refs`, `a_push_request_is_checked`,
  `a_card_says_which_branch_or_tag_a_push_deletes`, `a_lasting_choice_on_a_push_card_says_what_it_covers`,
  `a_grant_saved_by_2_2_0_covers_a_push_request`.
- [x] Card line: "git wants to delete a branch in a repository at github.com, which may not be reversible"
  (`a tag`, `overwrite`, `delete or overwrite 3 branches or tags`). Rows: the repository's address, then
  `branch to delete: x` and so on.
- [x] Lasting note: Allow reaches every force push and delete in the repository by any tool; Deny blocks every push,
  fetch and clone at the host, and anything else that can change things there (the deny grant is
  `call /net/<scheme>/<host>/`, and git fetches with `POST`).

### Task 2: Egress reads pushes

**Files:** Create `core/pidroid-core/src/egress/push.rs`; modify `egress/mod.rs`, `egress/secrets.rs`; test in both and
`core/pidroid-core/tests/egress_push.rs`.

**Interfaces:** `push::is_push(&PreparedRequest) -> bool`; `push::destructive(&PreparedRequest) -> Result<Option<Request>, String>`;
`PreparedRequest::git_ancestry: Vec<String>`.

- [x] A push is recognised by its decoded path's last segment, its content type, or a body that starts with a ref command.
- [x] Every hop: after the ordinary check allows it and before any secret is read, `destructive` runs on the blocking
  pool; `Some(request)` goes to `Broker::ask`.
- [x] Bounds, for the whole push: a commit of at most 1 MiB, 512 MiB inflated, 8 MiB of ancestry in all its headers,
  262,144 commits and parents kept, 2,097,152 parents followed. Past them: not proven. More than 1000 commands, or more
  than 20 destructive ones: refused. An aborted fetch ends the reading.
- [x] Integration tests against `git http-backend`, by raw `fetch_open`: a delete and a non-fast-forward are refused with
  a grant for the whole host and the ref stays; a fast-forward passes; gzip and escaped paths do not bypass; a lasting
  grant and a Once answer cover what they name.

### Task 3: The git tool declares and proves

**Files:** Create `runtime-js/src/builtins/git/ancestry.ts`; modify `git/index.ts`, `git/http.ts`, `approvals.ts`,
`agent-docs/docs/extensions.md`; test `runtime-js/test/git.test.mjs`, `core/pidroid-core/tests/git_tool.rs`.

- [x] `gitPushRequest(url, changes)` in `approvals.ts` builds Task 1's request; the tool declares it for `force` and `delete`.
- [x] `ancestry(git, {fs, dir, cache}, from, to)` returns the header's value, or `undefined` (no chain, over 4 MiB, or not within
  10,000 commits);
  `onPrePush` calls it for an update that is not forced.
- [x] Runtime test: a fast-forward of `main` onto a pushed branch asks nothing.

### Task 4: Documents

- [x] Architecture spec §7.3, `docs/release/known-limits.md`, release notes on both tickets, close them.

## What remains

- Refs changed another way, such as GitHub's REST or GraphQL API, are ordinary requests under the site's grants.
- Rust relies on the server refusing a false old-id, as git does.
- An extension's update that neither the pack nor a header proves asks as an overwrite; outside a tool call it fails.
