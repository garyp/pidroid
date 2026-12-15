# PiDroid v2: git and tickets in the app (Phases 7b and 7c)

Status: design, 2026-12-14. Owner requests and answers are dated in place.

## Why

The owner works on PiDroid's code from inside the PiDroid app, and wants the agent there to read, create and update
the project's tickets (`.tickets/`, wedow/ticket's format, used by cloud agents through `scripts/tk`) and get the
changes back to GitHub (owner, 2026-12-14). The agent in the app has no bash, so `scripts/tk` can't run.

Owner answers (2026-12-14):
- Ticket changes go to a branch, not straight to `main`.
- It must work offline; changes go to GitHub later.
- Build it now, before Phase 8 (the two don't depend on each other; Phase 8 follows in a day or two).
- Phase 7b: expose isomorphic-git through one thin tool that code mode can call, rather than a set of git tools, to
  get started. Phase 7c: the tickets tools, a priority, so the agent has something better than editing ticket files
  by hand. Then, as a fast follow: native SHA-1 and compression in the runtime.
- The git tool needn't be limited to garyp/pidroid: generic costs nothing extra.
- Git on the phone: start with isomorphic-git, as a plain Pi Durable extension. Move hot paths into Rust only if it
  turns out too slow. Disk space for clones is not a concern.
- No Rust changes unless the core has a real gap for this.
- The tickets tools must be generic (the owner will use the same setup on other projects) and must cost little context
  in conversations that don't work on code.
- Concern: building a whole git extension before tickets work. Answer: one passthrough tool first (Phase 7b).

## Approaches considered

1. **Tickets synced through GitHub's REST API** (a local copy of `.tickets/`, pushed as one commit through the Git
   Data API, as `open_pull_request` does). Small, no git. But it is a one-off sync for one folder, and it doesn't help
   with anything else the owner wants to do with repos on the phone.
2. **A git extension on isomorphic-git, and a tickets extension over plain files (chosen).** Tickets edit files in a
   local clone; git commits and pushes them. Each piece is generic and useful alone, and offline work is git's normal
   mode. For git, a set of purpose-built tools (clone, status, pull, branch, commit, push) was weighed against one
   passthrough tool; the passthrough came first (owner, 2026-12-14): it covers every isomorphic-git command with
   little code, and scripts can build workflows on it.
3. **Git in Rust (`gix` or `git2`).** Faster, but needs Rust work the owner wants to avoid, and `git2` is C code to
   build for Android. Kept as the fallback for hot paths.

## Upstream check

- **isomorphic-git 1.45.12** (latest on npm, 2026-12-14; `index.d.ts`): `clone` (with `depth`, `singleBranch`),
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

Built-in extensions in `runtime-js/src/builtins/`, generic in code. Built in, not installed: `git` brings npm packages
(isomorphic-git and its dependencies), which installed extensions can't until Phase 9. As built-ins, Phase 7's
own-code editing covers them.

Code mode scripts can't run isomorphic-git themselves: a script runs in its own sandboxed process and reaches files
and the network only through tools (binary-capable code mode is Phase 18). So isomorphic-git runs in the main runtime,
behind a tool that scripts call.

### Phase 7b: the `git` tool

One deferred tool, `git`: `{ op, dir, args }`. It is generic and kept simple (owner, 2026-12-14).
- `op` is any command isomorphic-git exports (`clone`, `fetch`, `pull`, `fastForward`, `merge`, `cherryPick`,
  `commit`, `add`, `push`, `log`, `init`, `tag`, ...); names that aren't commands (constants, `Errors`) are refused.
  `args` are its arguments, minus what the tool supplies; callback options (`walk`, `filter`) can't pass through
  JSON. The description links isomorphic-git's docs and says how to rebase (`cherryPick` each local commit onto the
  fetched base; the owner's rule is rebase, not merge, `CLAUDE.md` "Git").
- `dir` is any folder path; the user's normal approval for that folder governs it. The tool supplies `fs`, `http`,
  `dir` and `cache`. The agent's `read`, `write` and `edit` tools work on the working tree like any other file.
- No guard on pushing to the default branch: that is the remote's policy (branch protection), not the tool's. Force
  push and remote branch delete (`force` or `delete` truthy) are allowed but declare their own approval request; a
  standing grant on the origin still covers it until an always-ask request exists (`pid-yh90`). The default author is
  neutral (`PiDroid agent <agent@pidroid.invalid>`) unless the call gives one.
- `push` can also open a pull request, for GitHub remotes (the REST call `open_pull_request` already makes).
- Results are plain data (JSON), so scripts can use them; long operations name the tool call (`signal`), so they show
  progress and can be cancelled.

Pieces:
- An `fs` adapter from `ExecutionEnv` to isomorphic-git's `fs` (stat fields from `fileInfo`; `lstat` = `stat`;
  symlink and chmod unsupported; mode 100644 for every file).
- An `http` adapter over the runtime's `fetch`, so every request goes through Rust egress and its normal `net` grants
  and cards: reads of a host ask once, pushes ask as writes do. Credentials are egress placeholders, never values.
- A short note in the repo's `tickets` skill for agents without `scripts/tk`: until Phase 7c, edit `.tickets/` files
  directly, following the format, and list ready tickets with a code mode script.

The flow: clone once; pull `main`; branch (e.g. `tickets/2026-12-14`); edit tickets, offline or not; commit; push with
a PR when online. One ticket per file keeps conflicts rare.

### Phase 7c: `tickets`

A TypeScript library for wedow/ticket's file format and rules (frontmatter fields, id scheme with a prefix, `ready` and
`blocked` from `deps`, `dep cycle`), and tools over it, all deferred. It works on any folder's `.tickets/`; nothing in
it is PiDroid-specific. Conventions stay in each repo's own `tickets` skill (`.agents/skills/tickets/SKILL.md`), which
the agent reads from the clone. Everything is JS in the extension, using packages the bundle already has (`yaml`), so
the on-device agent can build it through Phase 7's own-code editing, with tests and parity checks added from a cloud
session.

| Tool | Covers (`tk`) |
|------|------|
| `ticket_list` | `ls`, `ready`, `blocked`, `closed`, filters (status, tag, type, parent), `dep cycle`. Compact rows, or JSON for code mode (stands in for `query`). |
| `ticket_show` | `show`, optionally with `dep tree`. |
| `ticket_write` | `create` (every option), status (`start`, `close`, `reopen`, `status`), field changes (title, type, priority, tags, parent, description, design, acceptance: `tk` has none), `add-note`, `dep`/`undep`, `link`/`unlink`. Refuses a change that makes a dependency cycle. |

Left out: `edit` (field changes replace it), `migrate-beads`. Parity tests run the library and the pinned `tk` on the
same fixtures and compare files and listings.

A prompt section of one line appears only when a folder the git tool cloned into has `.tickets/`, naming the tools and the
repo's skill. A prompt template "what's ready" lists `ticket_list` ready rows.

### Rust

Only what the core lacks:
1. **Phase 7b: the GitHub token on `github.com`.** `secrets/presets.rs` `github_binding` binds the token to
   `https://api.github.com` with `Bearer`. Git's HTTP traffic goes to `https://github.com`. First step of the build:
   find out whether GitHub's git endpoint accepts `Authorization: Bearer <token>`. If yes, add the origin. If it only
   takes Basic (`x-access-token:<token>` base64), egress needs a Basic auth slot that encodes after the swap. Remotes
   on other hosts work without a token (public) until a secret is bound to them.
2. **Fast follow: hashing and compression in the runtime** (owner, 2026-12-14). SHA-1 in `crypto.subtle.digest`, and
   native `CompressionStream` and `DecompressionStream` (`deflate`, `deflate-raw`, `gzip`) in the runtime's shims
   (`core/runtime/src/shims/globals.js` and its Rust side). isomorphic-git 1.45.12 uses only the SHA-1: it never
   feature-tests `DecompressionStream` (`pid-ep7e`), and its deflate test needs `Blob` (`pid-ejl9`).

### Editing PiDroid's own code (Phase 7)

The question (owner, 2026-12-14): can Phase 7's code use the git extension? Mostly no, by design: the overlay, its
builds, smoke steps, watchdog and approval card are Rust's, because the running code is the security boundary's to
change; JS git must not write it. Two smaller wins are possible later, as tickets:
- `open_pull_request` could push an overlay generation through a clone instead of the Git Data API. Little gain: that
  code is short and works without a clone.
- New: edit `runtime-js` in the clone, then propose it to the overlay through `propose_source_change`, so the agent
  works on the real repo (history, other files) and the Rust gate stays.

## Testing

- Node tests of the `fs` and `http` adapters and the `git` tool's guards, against a local git server fixture (a bare
  repo served over HTTP on loopback) with `test-key`.
- A runtime test that clones, commits and pushes in QuickJS against the fixture, with a timing line for a clone the
  size of the real repo, before and after the fast follow.
- Phase 7c: the tickets library's parity with `tk`, and the tools.
- One emulator journey: clone, change a ticket, commit, push to the fixture. Lean, per the owner.

## Later (tickets)

- Which repos a conversation works on, per project, and tokens for git hosts other than GitHub (Phase 19).
- The tickets dashboard as an extension surface (after Phase 8).
- More Rust fast paths if clones are still slow after the fast follow.
