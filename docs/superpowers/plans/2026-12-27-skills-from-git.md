# Skills from a git URL (pid-vl6x)

Design and plan. Product calls: the product manager, 2026-12-27. Design ruling: the software architect, 2026-12-27
("option C").

## Behaviour

- Settings → Skills → **Add from git**: URL (https only), optional ref (branch, tag or full 40-hex commit id; empty
  is the default branch), optional folder. A pasted `https://github.com/<o>/<r>/tree/<ref>/<folder>` link fills
  those in (the first path segment after `tree` is taken as the ref).
- No `SKILL.md` at the folder: the screen lists the folders that have one; the user picks one. One skill per add.
- The review is today's (name, description, `SKILL.md`, every file, scripts note) plus URL, ref and resolved commit.
  Nothing is written before **Turn on**.
- A skill from a branch has **Check for update**; one from a tag or commit has **Change version** (a new ref). Both
  fetch again; unchanged files say "Up to date"; changed files show the review with a diff against what is
  installed, and **Turn on** applies exactly that. Nothing checks by itself.
- The source (URL, ref, folder, commit) shows on the skill's row.
- A failure (network, not a skill, over a cap, changed while reviewing) leaves the installed skill as it was.
- Private repositories: only with a saved secret whose binding covers the URL's origin and has a `Basic ` slot (the
  GitHub token for github.com). The screen says so.
- Not here: installing from chat, automatic updates.

## Caps

Skill files: `SKILL_RULES` (256 files, 1 MiB a file, 4 MiB in all, 8 path segments). Fetch: 32 MiB of response,
2 minutes. Folder list: 32 entries.

## Approaches

- Fetch in Rust with gix network features: rejected (architect): git code is leaving the Rust core, and it would
  parse remote packs in the trusted process.
- A standalone extension with the model driving (`git` clone + `propose_skill`): rejected: the source would be
  model-asserted, adding would need a model, and Settings could not offer updates.
- **Chosen:** the runtime half of the core skills feature fetches with isomorphic-git, under a lease for a job the
  user started on a trusted screen. Rust records the source from what the user typed and reviews the fetched files
  with the existing exact-hash review.

## Design

- **User job lease** (core primitive, `broker`): `Broker::user_job(scope) -> UserJob` mints a lease token whose
  requests are decided by the scope alone, never by grants and never with a card: allowed are `net:` GET and POST to
  the scope's origin under its path prefix, and `fs:` under its folder; everything else is denied. So a redirect to
  another origin is refused. Dropping the `UserJob` ends the lease. The scope's `local` flag (set only because the
  user typed the host) lets egress connect to a private or LAN address for that origin. Rust knows a URL prefix, an
  origin and a folder, not git.
- **Runtime** (`runtime-js/src/skill-source.ts`, runtime proper): `fetchSkillSource({url, ref, folder, staging,
  auth, lease})` → `{commit, kind: "branch" | "tag" | "commit"}` or `{folders}`. Shallow, single branch,
  `noCheckout`; reads the tree and writes only the chosen folder's regular files to `<staging>/skill/`. Symlinks and
  submodules are refused. It imports nothing from `builtins/git`.
- **Rust** (`skills/source.rs`): validates the URL and folder, picks the secret, opens the job, calls the runtime,
  reads `<staging>/skill` with `SKILL_RULES` into a snapshot, removes the staging folder, and stages a review.
  `commit` and `kind` are the runtime's report.
- **Record**: a `skills.json` entry gets an optional `source {url, ref, folder, commit, kind}`, written at approval
  from the staged review. 2.3.0 records read unchanged (no version change). A skill replaced by an import or an
  agent proposal loses its source. Export and restore carry it.
- **Update**: the staged review remembers the installed hash it was compared with; approval is refused if the
  installed files changed since. A fetched skill whose `name` differs from the installed one is refused.

## Tasks (each test-first)

1. `broker`: user job lease. Tests: in scope allowed with no card and no grant; other origin, path outside the
   prefix, fs outside the folder, any other verb denied although grants allow it; ended lease covers nothing.
2. `egress`: a job with `local` reaches a private address on its origin only; a cross-origin redirect is refused.
3. Record: `source` round-trips, is cleared by other replacements, survives export/restore, 2.3.0 record loads.
4. `runtime-js`: `fetchSkillSource` against the git test server: branch, tag, commit id, default branch, folder,
   folder listing, symlink refused, size cap.
5. `skills/source.rs` and `Agent`: add, check (up to date / diff / renamed / changed while reviewing), every failure
   leaves the skill; staging removed.
6. UI API (FRB) and Flutter: add dialog with tree-link parsing, folder picker, review with source and diff, row
   source line and buttons. Widget tests.
7. Journey against the mock git server on a run.cloud emulator, offline use, screenshots for acceptance.
