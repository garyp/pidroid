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

## Pre-release data policy

- PiDroid v2 has no users and no data to preserve. Write no backwards-compatibility or migration
  code. On a breaking change to any stored format (databases, sealed files, data-dir layout),
  bump the version, refuse to open older data with a clear "delete the data dir" error, and
  start from scratch. Keep one current schema, not a chain of migrations.
- This applies to PiDroid's own code only. Use an upstream library's own migrations (e.g. Pi Durable's
  `SqliteStorage` schema upgrades) rather than refusing its older data (owner, 2026-12-04).

## Dependencies (owner, 2026-11-26)

- **Android/Kotlin:** use Jetpack (AndroidX) libraries freely and prefer them to hand-rolled
  code. Ask the owner before adding any other third-party library, unless it is a de facto
  Android standard (e.g. Okio, Retrofit, OkHttp).
- **Flutter/Dart and Rust:** don't reinvent the wheel; use a widely used third-party package
  when it provides what we need. Ask the owner before adding a lesser-known one.

## Check upstream before building (owner, 2026-11-27)

- Use the latest published upstream docs and code (check the current version first), not only the
  pinned version or memory: these libraries change fast. Note when a newer version changes the answer.
- Before designing or building anything that integrates with Pi Durable, pi-ai, A2UI, Flutter,
  flutter_rust_bridge or Android, read the upstream docs, types and examples for that area and
  use the upstream capability, recommended pattern or example if one exists. Don't rely on
  memory of how a library works; cite the upstream file or page in the plan or report.
- Only build something custom when upstream has nothing suitable, and say why in the plan.

## Testing cadence (owner, 2026-12-04)

- A task runs only the tests relevant to its change (focused `cargo nextest` targets, `npm test`, the affected
  Flutter tests). The full `scripts/test.sh` and the emulator journeys run at the end of each phase, and at
  intermediate milestones in bigger phases.
- In a cloud session Flutter and the Android SDK are installed but not on PATH; `scripts/test.sh` then silently skips
  its Flutter and Android steps. Before the phase-end run (and any emulator run):
  `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.

## Autonomy between phases (owner, 2026-12-04)

- When a phase finishes, plan the next one and start it without waiting for the owner to review the spec or plan.
  Decide open questions yourself, record each decision and the question behind it, and present them to the owner at
  the end of the phase.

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

## Git (owner, 2026-12-14)

- To bring a PR branch up to date with main, rebase it onto main; don't merge main into it.

## Models and environment (owner)

- Credits are limited: use cheaper models such as Sonnet for routine subagent work (implementers, task reviewers,
  mechanical edits) when they can do it.
- When a site you need is blocked, ask the owner to allow it rather than deciding with incomplete information.
- The owner declined adding the Android NDK install to the cloud environment's setup script; don't propose it again.

## Agent memory (owner, 2026-12-14)

@docs/agent-memory/MEMORY.md

- This file holds the owner's guidance. `docs/agent-memory/` holds what agents learned on their own: environment
  quirks, test lessons, working habits. Keep the two apart: something the owner tells you goes here, with
  "(owner, date)"; something you work out yourself goes in the memory directory.
- Layout: one memory per topic file, with frontmatter `name`, `description` (one line, used to judge relevance) and
  `last-checked` (a date). `MEMORY.md` is the index, loaded above: one line per memory, a link and a short hook, no
  content of its own. Keep it under about 100 lines. Read a memory's file when its topic comes up.
- Maintain the directory without asking the owner: add what a future agent would otherwise have to rediscover,
  update an existing file before creating a new one, correct memories that turn out wrong, and delete ones that are
  stale or no longer earn their place. Keep the index in step, and bump `last-checked` when you confirm a memory.
  Commit memory changes with the work they came from.
- Memories are secondary to this file: where they disagree, this file wins, and fix the memory. They can go out of
  date: recheck one before relying on it when it matters.
- Not for memories: open work (that's a ticket), design (specs and plans), secrets or personal information.

## Tickets (owner, 2026-12-13)

This project uses a CLI ticket system for task management: `scripts/tk` (wedow/ticket, pinned; it fetches itself
into `~/.cache` on first use). Run `scripts/tk help` when you need it. Tickets are Markdown files in `.tickets/`,
committed with the work they describe.

- **Tickets hold all open work:** roadmap phases, plan tasks, follow-ups, deferred review findings, flaky tests and
  owner actions. Specs, plans and decision docs keep the detail; a ticket names the file and section instead of
  copying it. Work found and not done now gets a ticket before the session ends, not only a note in a ledger, a
  scratch file or a chat message (`.superpowers/` is gitignored and deleted at phase end).
- **At session start:** `scripts/tk ready` (open work with its dependencies done) and
  `scripts/tk ls --status=in_progress`.
- **Types:** `epic` is one roadmap phase, titled `Phase N: <name>` (the phases are in
  `docs/superpowers/decisions/v2-list.md`); `feature` is a user-visible capability; `task` is engineering work,
  including design and planning; `bug` is wrong behaviour; `chore` is tests, tooling, docs and cleanup.
- **Phases:** each phase epic depends on the one before it (`scripts/tk dep`), so the order is the owner's. Phase
  planning starts with one design ticket under the epic (`--parent`). When the plan is written, each plan task gets
  a child ticket of the epic, with `dep`s in the plan's order. The SDD ledger stays the per-plan execution log. At
  phase end, every deferred finding still open becomes a ticket: one per item, or one ticket listing small ones.
  A follow-up to work that isn't merged yet depends on that phase's epic, and a phase-N child that can't start
  before the previous phase ends depends on that phase's epic. Check with `scripts/tk dep cycle` after adding deps.
- **Priority:** 0 blocks current work or a release; 1 this phase; 2 the default, soon; 3 later; 4 someday.
- **Tags:** `phase-N` for work tied to a phase. Areas: `core`, `runtime-js`, `ui`, `android`, `a2ui`, `tests`,
  `tooling`, `docs`, `security`, `ux`. `review` is a deferred review finding; `flaky` is a flaky test; `upstream`
  waits on or reports to an upstream project. `owner` needs the owner's decision or action: don't close an `owner`
  ticket without the owner's answer.
- **Links:** `--external-ref gh-<n>` for a garyp/pidroid PR or issue. `scripts/tk link` connects related tickets,
  e.g. follow-ups a design should consider.
- **Writing a ticket:** the title says what to do; the description says why, where (file paths) and the source
  (doc, review, commit); add `--acceptance` when "done" isn't obvious. Never put secrets or personal information in a
  ticket. Tickets have no assignee (`scripts/tk` drops tk's default).
- **Status:** `scripts/tk start <id>` when work begins. Close a ticket in the commit that finishes it, and put its id
  in the commit message, e.g. `(pid-ab12)`. A ticket closed without the work done gets a note saying why first
  (`scripts/tk add-note`).
