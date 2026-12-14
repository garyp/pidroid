# PiDroid v2: git and tickets in the app (Phase 7b)

Status: design, 2026-12-14. Owner requests and answers are dated in place.

## Why

The owner works on PiDroid's code from inside the PiDroid app, and wants the agent there to read, create and update
the project's tickets (`.tickets/`, wedow/ticket's format, used by cloud agents through `scripts/tk`) and get the
changes back to GitHub (owner, 2026-12-14). The agent in the app has no bash, so `scripts/tk` can't run.

Owner answers (2026-12-14):
- Ticket changes go to a branch, not straight to `main`.
- It must work offline; changes go to GitHub later.
- Build it now, before Phase 8 (the two don't depend on each other; Phase 8 follows in a day or two). Hard-code
  garyp/pidroid for now; making it generic is later work.
- Git on the phone: start with isomorphic-git, as a plain Pi Durable extension. Move hot paths into Rust only if it
  turns out too slow. Disk space for clones is not a concern.
- No Rust changes unless the core has a real gap for this.
- The tickets tools must be generic (the owner will use the same setup on other projects) and must cost little context
  in conversations that don't work on code.
- Concern: building a whole git extension before tickets work. Answer: build a minimal git first (below).

## Approaches considered

1. **Tickets synced through GitHub's REST API** (a local copy of `.tickets/`, pushed as one commit through the Git
   Data API, as `open_pull_request` does). Small, no git. But it is a one-off sync for one folder, and it doesn't help
   with anything else the owner wants to do with repos on the phone.
2. **A git extension on isomorphic-git, and a tickets extension over plain files (chosen).** Tickets edit files in a
   local clone; git commits and pushes them. Each piece is generic and useful alone, and offline work is git's normal
   mode.
3. **Git in Rust (`gix` or `git2`).** Faster, but needs Rust work the owner wants to avoid, and `git2` is C code to
   build for Android. Kept as the fallback for hot paths.

## Upstream check

- **isomorphic-git 1.45.11** (latest on npm, 2026-12-14; `index.d.ts`): `clone` (with `depth`, `singleBranch`),
  `fetch`, `pull`, `fastForward`, `merge` (`abortOnConflict: false` leaves conflict markers), `cherryPick`, `commit`,
  `add`, `remove`, `status`, `statusMatrix`, `branch`, `checkout`, `push`, `log`, `listBranches`. No `rebase`: it is
  `cherryPick` of each local commit onto the new base. It takes an `fs` object (promise API: `readFile`, `writeFile`,
  `unlink`, `readdir`, `mkdir`, `rmdir`, `stat`, `lstat`, optional `readlink`, `symlink`, `chmod`) and an `http`
  object (`request({ url, method, headers, body })` returning an async-iterable body). It uses
  `DecompressionStream` when present and pako otherwise; SHA-1 is its own JS when `crypto.subtle` lacks it.
- **Pi Durable 1.8.0:** tools with `deferred: true` cost no context until `tool_search` loads them, and code mode
  reaches them too (as PiDroid's MCP tools do, `runtime-js/src/builtins/mcp-http/tools.ts`). `ExecutionEnv`'s
  `FileSystem` (`dist/env/index.d.ts`) has binary reads and writes, `fileInfo` (kind, size, mtime), `listDir`,
  `createDir`, `remove`, `renameFile`, `exists`; no symlinks or modes.
- **PiDroid's runtime:** `fetch` sends and streams binary bodies (`core/runtime/src/shims/globals.js` `fetch`);
  `crypto.subtle.digest` has SHA-256/384/512 but not SHA-1; there is no `DecompressionStream`.

## Design

Two built-in extensions in `runtime-js/src/builtins/`, both generic in code, with garyp/pidroid as the only
configured repo for now. Built in, not installed: they bring npm packages (isomorphic-git and its dependencies), which
installed extensions can't until Phase 9. As built-ins, Phase 7's own-code editing covers them.

### `git` (minimal first)

Clones live under `/files/repos/<name>/` (for now one: `/files/repos/pidroid`, from `https://github.com/garyp/pidroid`).
The agent's `read`, `write` and `edit` tools work on the working tree like any other file.

Minimal tool set, all deferred:

| Tool | Does |
|------|------|
| `git_clone` | Shallow, single-branch clone of `main` into `/files/repos/<name>`. Refuses if the folder exists. |
| `git_status` | Current branch, ahead/behind the remote branch as last fetched, changed files. |
| `git_pull` | Fetch, then fast-forward the current branch. If it can't fast-forward, says so and changes nothing. |
| `git_branch` | Create a branch from the current commit and switch to it, or switch to an existing one. |
| `git_commit` | Stage the given paths (or all changes) and commit, with author from settings. |
| `git_push` | Push the current branch to `origin` under the same name; never `main`, never force. Optionally open a PR to `main` (the REST call `open_pull_request` already makes). |

Later, in this phase if time allows, otherwise tickets: `git_rebase` (cherry-pick onto the fetched `main`; the owner's
rule is rebase, not merge, `CLAUDE.md` "Git"), merges with conflict markers, `git_log`, `git_diff`, deleting branches.

Pieces:
- An `fs` adapter from `ExecutionEnv` to isomorphic-git's `fs` (stat fields from `fileInfo`; `lstat` = `stat`;
  symlink and chmod unsupported; mode 100644 for every file).
- An `http` adapter over the runtime's `fetch`, so every request goes through Rust egress and its normal `net` grants
  and cards: reads of `github.com` ask once, pushes ask as writes do. The token is egress's placeholder, never the
  value.
- Long operations name the tool call (`signal`), so they show progress and can be cancelled.

### `tickets`

A TypeScript library for wedow/ticket's file format and rules (frontmatter fields, id scheme with a prefix, `ready` and
`blocked` from `deps`, `dep cycle`), and tools over it, all deferred. It works on a folder's `.tickets/` (for now the
clone's); nothing in it is PiDroid-specific. Conventions stay in each repo's own `tickets` skill
(`.agents/skills/tickets/SKILL.md`), which the agent reads from the clone.

| Tool | Covers (`tk`) |
|------|------|
| `ticket_list` | `ls`, `ready`, `blocked`, `closed`, filters (status, tag, type, parent), `dep cycle`. Compact rows, or JSON for code mode (stands in for `query`). |
| `ticket_show` | `show`, optionally with `dep tree`. |
| `ticket_write` | `create` (every option), status (`start`, `close`, `reopen`, `status`), field changes (title, type, priority, tags, parent, description, design, acceptance: `tk` has none), `add-note`, `dep`/`undep`, `link`/`unlink`. Refuses a change that makes a dependency cycle. |

Left out: `edit` (field changes replace it), `migrate-beads`. Parity tests run the library and the pinned `tk` on the
same fixtures and compare files and listings.

A prompt section of one line appears only when a configured repo is cloned and has `.tickets/`, naming the tools and the
repo's skill. A prompt template "what's ready" lists `ticket_list` ready rows.

The flow: clone once; `git_pull` on `main`; `git_branch` (e.g. `tickets/2026-12-14`); edit tickets, offline or not;
`git_commit`; `git_push` with a PR when online. One ticket per file keeps conflicts rare; a PR that conflicts is
resolved by the owner on GitHub until `git_rebase` exists.

### Rust

Only what the core lacks:
1. **The GitHub token on `github.com` (needed).** `secrets/presets.rs` `github_binding` binds the token to
   `https://api.github.com` with `Bearer`. Git's HTTP traffic goes to `https://github.com`. First step of the build:
   find out whether GitHub's git endpoint accepts `Authorization: Bearer <token>`. If yes, add the origin. If it only
   takes Basic (`x-access-token:<token>` base64), egress needs a Basic auth slot that encodes after the swap.
2. **Speed, only if measured too slow:** SHA-1 in `crypto.subtle.digest` and a native `DecompressionStream`.

### Editing PiDroid's own code (Phase 7)

The question (owner, 2026-12-14): can Phase 7's code use the git extension? Mostly no, by design: the overlay, its
builds, smoke steps, watchdog and approval card are Rust's, because the running code is the security boundary's to
change; JS git must not write it. Two smaller wins are possible later, as tickets:
- `open_pull_request` could push an overlay generation through a clone instead of the Git Data API. Little gain: that
  code is short and works without a clone.
- New: edit `runtime-js` in the clone, then propose it to the overlay through `propose_source_change`, so the agent
  works on the real repo (history, other files) and the Rust gate stays.

## Testing

- Node tests of the `fs` and `http` adapters, the tickets library (parity with `tk`) and the tools, against a local
  git server fixture (a bare repo served over HTTP on loopback) with `test-key`.
- A runtime test that clones, commits and pushes in QuickJS against the fixture, with a timing line for a clone of the
  real repo size.
- One emulator journey: clone, create a ticket, commit, push to the fixture. Lean, per the owner.

## Later (tickets)

- Generic repos: which repos a conversation works on, per project (Phase 19), not the one hard-coded repo.
- `git_rebase`, merges with conflict markers, log and diff, if not done in this phase.
- The tickets dashboard as an extension surface (after Phase 8).
- Rust fast paths if clones are slow.
