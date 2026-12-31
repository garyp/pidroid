# Notes for Claude

## run.cloud (Android emulators)

- Upload apps with the `runcloud` CLI, not the run.cloud MCP upload tools. The MCP
  `create_app_upload` → `finish_app_upload` flow is broken: finish reports
  "No app with appId … exists" even after a good PUT.
- CLI setup in a cloud session (the proxy injects the real credential):

  ```bash
  npm i runcloud@0.2.232   # in a scratch dir
  export NODE_USE_ENV_PROXY=1 NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt RUN_CLOUD_API_KEY=rc_dummy
  npx runcloud asset push --name <name> --json <file.apk>
  ```

  `NODE_USE_ENV_PROXY=1` is required: Node's built-in fetch ignores HTTPS_PROXY otherwise. It needs Node >= 22.21 or >= 24.5.
- The asset id it prints works as the appId for the MCP `install_app` / `launch_app` tools
  and for `runcloud android ...` commands.
- run.cloud Android emulators run Android 16 (API 36, `sdk_gphone64_x86_64`, checked 2026-11-25).
  An APK with a higher minSdk fails to install, and run.cloud reports that failure as a
  misleading `api_origin_unavailable` error and ends the session (seen via the MCP `install_app` tool).

## Data compatibility (owner, 2026-12-21)

- An update from one release build (`app.pidroid`, tagged `v*`) to a later one keeps the user's data. When a stored
  format (databases, sealed files, data-dir layout) changes, migrate data written by the last release; avoid
  breaking changes. Make one only when it is truly needed: then bump the format version, refuse older data with a
  clear "Clear storage" error, and say so in the release notes.
- Between releases, formats may break freely: dev and debug builds, and unreleased commits, need not read each
  other's data. A format that changes several times between two releases needs one migration, from the last
  release's format, not a chain through each intermediate one.
- The first release (2.0.0) has no earlier release to migrate from.
- This applies to PiDroid's own code. Use an upstream library's own migrations (e.g. Pi Durable's
  `SqliteStorage` schema upgrades) rather than refusing its older data (owner, 2026-12-04).

## Offline self-modification (owner, 2026-12-16)

- Self-modification is core app functionality and must work fully offline from install: no network, account or token.
  Pushing upstream and tickets are optional extensions to it. Owner decision 34
  (`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`) records it; check designs against it.

## Extensions stand alone; the core stays lean (owner, 2026-12-21)

- Keep PiDroid's core as lean as possible. An extension, built-in or installed, must stand alone: it uses only the
  official PiDroid extension APIs (Pi Durable and the `pidroid:*` modules and host functions every extension gets),
  and neither the core nor another extension depends on special knowledge of it.
- Code that imports runtime internals, calls private host functions, or that the core calls or names directly is core,
  not an extension. Put it in the runtime proper, not in `runtime-js/src/builtins/`, and don't present it as a PiDroid
  extension, even when Pi Durable needs it registered through a Durable extension (task kinds are).
- Core code still keeps good encapsulation. Keep the core itself to a small set of primitives, and build the rest of
  the required functionality on them in a modular way. Where a feature has to be core because it uses private
  functions, build it as a self-contained unit in the spirit of an extension: its own module, a narrow interface, and
  as little special knowledge of it elsewhere as possible. Where that line falls is a judgment call.
- Owner decision 35 (`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`) records it; check designs
  against it.

## Trust the user (owner, 2026-12-25)

- As a general principle, the user is trusted. As long as the user has the information to make an informed decision,
  their choices are as trusted as the app's default choices. For example, don't lock down a user-selected model more
  than a pre-screened model that ships with the app.
- So where a user's choice carries a risk, tell them what they need to know to decide, rather than adding limits the
  defaults don't have.
- This is about the user's choices. It does not extend trust to the model's output or to JavaScript: the security
  boundary stays as owner decision 13 has it.
- Owner decision 36 (`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`) records it; check designs
  against it.

## Show only what the situation needs (owner, 2026-12-27)

- As a general UI principle, show only what the user needs for the current situation, and keep irrelevant detail out
  of the way. What the agent did under the hood (the specific tool calls, their arguments and the like) must still be
  easy to reach, so a power user can investigate and check the agent's behaviour whenever they want to.
- Progressive disclosure is one way to do it, and the owner's own example: a run of tool calls folded into one line,
  which opens to the list of slim tool calls, each of which opens to its details.
- How the product manager applies it (not the owner's words): folding is for detail, not for what needs the user, so
  approvals, questions, failures and anything waiting on the user stay visible without a tap.
- Owner decision 37 (`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`) records it; check designs
  against it.

## Architecture (2.4.0 retrospective, 2026-12-28)

- `docs/architecture.md` lists the owner's architecture commitments on one page. Check every design and review against
  it.
- Some work adds or changes core or public surface: a core mechanism, a `pidroid:*` export, a manifest key, a host
  function, a permission or grant kind, or a stored format. For that work:
  - Send the software architect the whole design before building, not a summary. The design says which commitments
    apply, names the nearest existing mechanism and why it is not reused.
  - List the new surface under a "New surface" heading in the PR description. The architect reads that part of the diff
    and answers yes or no before the merge; silence is not a yes.
  - If the architect wrote the design, a fresh reviewer without that context checks it against the page.
  - When the design is agreed, list the new surface for the owner in the project chat. It is information: don't wait
    for an answer.
- Other work needs none of this.

## Extension APIs follow standards (owner, 2026-12-29)

- An API given to extensions follows a web standard where one fits what we are building, with those also
  standardized for server runtimes first. Where none fits and a Node API does, it follows that. Where neither fits,
  it is our own. Within one area (all hashing, all compression) there is one consistent surface: if part of an area
  needs a custom API, the whole area gets it, not a mix of web, Node and custom calls.
- Owner decision 39 (`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`) records it; check designs
  against it.

## Limits come from the environment (owner, 2026-12-29)

- Limits come from the environment (storage, memory, time), and features scale to it: work on data of unknown size
  streams or pages and does not hold the whole in memory. Every limit names the resource it protects and the
  measurement behind its number. A guard against untrusted code or hostile data is set on the lower-level resource
  where it can be.
- Owner decision 40 (`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`) records it; check designs
  against it. `docs/superpowers/specs/2026-12-29-limits-from-the-environment.md` has a table for judging a limit.

## Dependencies (owner, 2026-11-26)

- **Android/Kotlin:** use Jetpack (AndroidX) libraries freely and prefer them to hand-rolled
  code. Ask the owner before adding any other third-party library, unless it is a de facto
  Android standard (e.g. Okio, Retrofit, OkHttp).
- **Flutter/Dart and Rust:** don't reinvent the wheel; use a widely used third-party package
  when it provides what we need. Ask the owner before adding a lesser-known one.
- **Updating one (owner, 2026-12-27):** read its release notes between the old and new versions for features worth
  using, and for PiDroid code that upstream can now replace or simplify, above all in the core dependencies (Pi
  Durable, pi-ai, pi-codemode, QuickJS, A2UI). Do the same for a core dependency left unchanged that has a newer
  version. Ticket what you find, to be prioritized with other work.

## Check upstream before building (owner, 2026-11-27)

- Use the latest published upstream docs and code (check the current version first), not only the
  pinned version or memory: these libraries change fast. Note when a newer version changes the answer.
- Before designing or building anything that integrates with Pi Durable, pi-ai, A2UI, Flutter,
  flutter_rust_bridge or Android, read the upstream docs, types and examples for that area and
  use the upstream capability, recommended pattern or example if one exists. Don't rely on
  memory of how a library works; cite the upstream file or page in the plan or report.
- Only build something custom when upstream has nothing suitable, and say why in the plan.

## Testing cadence (owner, 2026-12-04)

- Run tests and emulator runs in the session itself rather than triggering CI jobs by hand: it is much faster and
  costs no CI minutes (owner, 2026-12-24).
- A task runs only the tests relevant to its change (focused `cargo nextest` targets, `npm test`, the affected
  Flutter tests). Implementer subagents run no other checks.
- Before committing, format with `scripts/format.sh`.
- Run the whole of `scripts/pr-checks.sh` once, on the final commit, after review fixes are in. A later commit of
  your own needs that full run again.
- After a conflict-free rebase, run `scripts/pr-checks.sh --rebased <tested-commit>` instead, naming the commit the
  checks last passed on, from before the rebase: it reruns only the jobs the incoming commits can affect, and all of
  them when HEAD is not a clean rebase of that commit (owner, 2026-12-31). The script records the commit of each
  passing run of all the jobs on a clean tree, and runs all of them for a commit it has no record of.
- Run long commands in the background and wait on their end marker (`PR_CHECKS_EXIT=` for the PR checks) with polls
  under 5 minutes; check and merge agents run in the background, on Sonnet, with a small fresh context
  (`docs/agent-memory/long-commands.md`).
- Before merging, check the PR's "Skills used" list against the session's `Skill` calls
  (`docs/agent-memory/skills-used-check.md`).
- Before a merge, run only the usual PR CI checks (`.github/workflows/ci.yml`) that the changed files need, locally:
  `scripts/pr-checks.sh` picks and runs them (`--list` shows which).
  The full `scripts/test.sh`, the emulator journeys and the upgrade (update) check are for the release
  (`docs/release/checklist.md`), unless the PR changes something that specifically needs one of them (owner,
  2026-12-26).
- A thread may merge its own reviewed PR, without waiting for CI, once those local checks, equivalent to CI's, have
  passed on its final commit (owner, 2026-12-27). CI still runs; if a failure reaches `main`, fix it at once.
- The owner's standing approval for that merge, so it is not held up for a new one (owner, 2026-12-31): a thread may
  squash-merge a pull request of `garyp/pidroid` that it is already allowed to merge, with
  `gh api -X PUT repos/garyp/pidroid/pulls/<n>/merge -f merge_method=squash -f sha=<checked commit>`. It covers only merges these rules already
  allow (reviewed, and the local checks passed on the final commit), and nothing else: not a release publish, a force
  push or another repository.
- CI also runs on each push to `main` (owner, 2026-12-28). The thread that merged checks the run for its merge and,
  if it fails, fixes or reverts it at once.
- `scripts/test.sh` fails when Flutter or the Android SDK is missing (it skips those steps only with `--skip-flutter` /
  `--skip-android`). Flutter and the cargo tools come from mise: `mise install` once, `mise run setup-flutter` once per
  checkout (it writes `ui/android/local.properties`), then run everything through `mise exec --` (a cloud environment
  with Flutter already on PATH needs no mise). The Android SDK and NDK come from `mise run setup-android`; `ANDROID_HOME`
  comes from your environment (mise's plugin sets it when you leave it unset), and `ANDROID_NDK_HOME` follows from it.
  Make sure both are set before a full run and any emulator run.
- For a feature that talks to a real service, also do a quick check against the real server, even after the mock tests
  pass. Keep what the owner has to do for it to the minimum (owner, 2026-12-26).

## Autonomy between phases (owner, 2026-12-04)

- When a phase finishes, plan the next one and start it without waiting for the owner to review the spec or plan.
  Decide open questions yourself, record each decision and the question behind it, and present them to the owner at
  the end of the phase.

## Superpowers skills (owner, 2026-12-31)

- Every agent, subagents included, uses the actual superpowers skills, not only their names or a remembered version
  of the process. Invoke each with the Skill tool (`superpowers:<name>`). If the Skill tool answers "Unknown skill",
  find the file with `find ~/.claude/plugins -path '*/skills/<name>/SKILL.md'`, read all of it and the files it
  tells you to use, and follow them. If the command finds nothing, say so rather than working from memory.
- Where a skill and this file disagree, this file wins. In particular, don't wait for the owner to choose an
  approach, approve a spec or plan, or pick how to execute it, even where a skill says to: decide and record it
  ("Autonomy between phases").
- Which skill, when:
  - Before designing a feature or behaviour change: `brainstorming`.
  - Before fixing a bug or test failure: `systematic-debugging`.
  - For multi-step work: `writing-plans`, then `subagent-driven-development` or `executing-plans`.
  - Before writing implementation code: `test-driven-development`.
  - Before a merge: `requesting-code-review`; on getting a review: `receiving-code-review`.
  - Before saying something works or is done: `verification-before-completion`.
  - Before changing a skill or agent instructions: `writing-skills`.
  - And any other superpowers skill whose description fits.
- A subagent starts without this process. Each subagent prompt names the skills that apply to its task, says to
  invoke (or read) them as above before starting, and asks the report to list them.
- Each PR description has a "Skills used" list: author and subagents, each skill marked "invoked" (Skill tool) or
  "read" (SKILL.md).

## Advice from Fable in Phase 4 (owner, 2026-12-07)

- During Phase 4 planning and review, consult a subagent on the `fable` model when it would help, especially to
  weigh the importance and priority of risks and open issues (§9 rows, deferred review minors, adversarial findings).
- Fable advises; the controller stays the owner and decision maker. Record its advice and the ruling taken.

## Code comments (owner, 2026-12-14)

- Write comments for someone reading the code in the future, not for someone reviewing the diff. They describe the
  code as it is now: what it does and why.
- Don't narrate how the code used to be or how it got here ("now", "no longer", "instead of the old …", "was
  replaced by"). A future reader never saw the old version. Keep history only when it's needed to understand today's
  code. Words like "old" and "previous" are fine for run-time states (the old generation, the previous boot).
- Don't label comments with the development process: plan or task numbers, review-finding ids, rulings, commit
  hashes. If a design document explains the code, cite it by path and section instead. Spec section references are
  fine.
- Commit messages, PR descriptions, plans and decision docs are where change history belongs.

## Copy and error messages (owner, 2026-12-07)

- Add or change user-facing text, including error messages, whenever needed, without owner approval. Ask the owner
  only when there is a specific reason their input is needed (e.g. legal, brand or policy wording).

## Changelog (owner, 2026-12-24)

- `docs/CHANGELOG.md` is written only when a release is cut, never with each PR: see "Changelog" in
  `docs/release/checklist.md`.

## Releases (owner, 2026-12-28)

- The owner reviews the release notes once they are ready and before the release is finished.
- Ask the owner to test on their phone only when that release has something specific that needs an on-device test.
  Otherwise publish it without asking for a smoke test first. `docs/release/checklist.md` has the steps.

## Known limits (owner, 2026-12-26)

- `docs/release/known-limits.md` lists only the major unresolved issues and the things that would surprise the user
  (mainly security, privacy, data loss and money), in short plain entries without internals.
- It is not the bug backlog: minor bugs and unexpected behaviour a user is unlikely to notice go in tickets only.

## Git (owner, 2026-12-14)

- To bring a PR branch up to date with main, rebase it onto main; don't merge main into it.
- Open a PR when its work is ready for review, not as a draft while it is in progress (owner, 2026-12-14).
- One piece of work may be split into several pull requests, each on its own `claude/` branch, without asking each time
  (owner, 2026-12-29).

## Models and environment (owner, recorded 2026-12-14)

- Credits are limited: use cheaper models such as Sonnet for routine subagent work (implementers, task reviewers,
  mechanical edits) when they can do it.
- When a site you need is blocked, ask the owner to allow it rather than deciding with incomplete information.
- The owner declined adding the Android NDK install to the cloud environment's setup script; don't propose it again.

## Maven mirror in cloud sessions (owner, 2026-12-23)

- Cloud sessions hit Maven Central's rate limit (HTTP 429) in Gradle. Before the first Android build in one, add the
  session-local mirror settings without asking: no owner approval is needed. The script is in
  `docs/agent-memory/cloud-toolchain.md`. It stays in the container's Gradle home; never commit it to the build files.

## Agent memory (owner, 2026-12-14)

@docs/agent-memory/MEMORY.md

- This file holds the owner's guidance. `docs/agent-memory/` holds what agents learned on their own: environment
  quirks, test lessons, working habits. Keep the two apart: something the owner tells you goes here, with
  "(owner, date)"; something you work out yourself goes in the memory directory.
- Layout: one memory per topic file, with frontmatter `name`, `description` and `last-checked` (a date).
  `MEMORY.md` is the index, loaded above: one line per memory, a link and a short hook, no content of its own. The
  hook is the description, shortened; change both together. Keep the index under about 100 lines. Read a memory's
  file when its topic comes up.
- Maintain the directory without asking the owner: add what a future agent would otherwise have to rediscover,
  update an existing file before creating a new one, correct memories that turn out wrong, and delete ones that are
  stale or no longer earn their place. Keep the index in step, and bump `last-checked` when you confirm a memory.
  Commit memory changes with the work they came from.
- Memories are secondary to this file: where they disagree, this file wins, and fix the memory. They can go out of
  date: recheck one before relying on it when it matters.
- Not for memories: open work (that's a ticket), design (specs and plans), secrets or personal information.

## Tickets (owner, 2026-12-13)

- All open work is in tickets: roadmap phases, plan tasks, follow-ups, deferred review findings, flaky tests and
  owner actions. Work found and not done now gets a ticket before the session ends.
- At the start of a session (not in a subagent given a specific task), run `scripts/tk ready` and
  `scripts/tk ls --status=in_progress`.
- Use the `tickets` skill (`.agents/skills/tickets/SKILL.md`) for the CLI and the conventions before you create,
  change or close tickets.
- Search the existing tickets before creating one, especially for a bug or a failing test: reuse (and add a note to)
  the ticket already filed rather than filing a duplicate. Search main's tickets too (`git fetch` first), since another
  branch may have filed it (owner, 2026-12-15).
- When you start a ticket, mark it in progress in a commit of its own and push that commit to `main` at once, before
  the work itself. No pull request and no force push: make the commit on top of the latest `origin/main`, so the push
  is a clean fast-forward, with nothing from your work branch in it. For a new ticket, the same commit creates it and
  marks it in progress (owner, 2026-12-23).
- The owner's feature requests are not built straight away: file each as a ticket tagged `owner-observations`, and the
  product manager ranks it with all other work. In that ranking, owner observations and projects that grew out of an
  owner-observation ticket get more weight than other proposed work (owner, 2026-12-29).

## Epics (owner, 2026-12-14)

- New work gets no phase number: work now runs in parallel. Keep the existing numbered phases; make each new epic an
  unnumbered epic titled by name (the `tickets` skill says how to tag it).

## Skills (owner, 2026-12-14)

- Project skills live in `.agents/skills/<name>/SKILL.md`. Each has a symlink `.claude/skills/<name>` →
  `../../.agents/skills/<name>` so Claude Code finds it.
