# Phase 7c: Tickets tools in the app — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The agent in the app reads, creates and updates a repo's wedow/ticket tickets (`.tickets/`) through three
deferred tools, `ticket_list`, `ticket_show` and `ticket_write`, with the same files and listings `tk` makes, then
commits and pushes them with the `git` tool.

**Architecture:** A new built-in `runtime-js/src/builtins/tickets/`: a library for tk's format and rules (`lib/`), pure
TypeScript over a small file-system interface, and the three tools over Pi Durable's `ExecutionEnv`. `tool_search` is
installed whenever a deferred built-in exists, so the model can find `git` and the ticket tools with no MCP server
listed. No Rust changes.

**Tech Stack:** TypeScript (runtime-js, QuickJS), Pi Durable 1.8.0, Node test runner, the pinned `scripts/tk`
(wedow/ticket v0.3.2) for parity tests. No YAML parser: tk's frontmatter is line-based, and parity needs its rules.

**Spec:** `docs/superpowers/specs/2026-12-14-pidroid-v2-git-and-tickets-design.md` ("Phase 7c: `tickets`").
**Reference:** `docs/superpowers/references/tk-v0.3.2.md`: tk's exact behaviour (file format, ids, every command's
output and errors, ready/blocked, tree and cycle output, rewrite rules). It is the spec for parity; section numbers
below refer to it.

## Global Constraints

- Generic: nothing PiDroid-specific in code. Conventions stay in each repo's `tickets` skill.
- Parity with tk v0.3.2 on files and listing output, except the deliberate differences in the decisions doc
  (`docs/superpowers/decisions/2026-12-15-phase7c-decisions.md`): sorted order wherever tk uses awk hash or shell
  glob order (byte order of ids), correct `dep cycle` (no false cycles), titles containing `|` kept whole, a
  `dep` that would make a dependency cycle refused (links are not dependency edges), id collisions retried.
- Tickets live in `<dir>/.tickets/`, `dir` being the repo folder (as `TICKETS_DIR` defaults to `<repo>/.tickets`).
- Id prefix: the prefix shared by every existing ticket id in the folder; with none, or mixed, tk's rule (reference
  §2) on the basename of `dir`. `ticket_write` `create` takes an optional `prefix`.
- No assignee by default (as `scripts/tk` passes `-a ""`); `assignee` may be given.
- Timestamps are UTC `YYYY-MM-DDTHH:MM:SSZ`; ids use `crypto.getRandomValues`, 4 chars of `[0-9a-z]`.
- All three tools are `deferred: true`, results JSON-safe; `ticket_list` and `ticket_show` declare `read` on
  `<dir>/.tickets`, `ticket_write` declares `read` and `write` (`declareCapabilities`, `src/approvals.ts`, as the `git`
  built-in does with `normalizeToolPath`).
- Code comments follow `AGENTS.md` "Code comments"; no backwards-compatibility code.
- Commit by explicit path; never stage `runtime-js/dist`. Close each task's ticket in the commit that finishes it.
- Tests per task are focused (`AGENTS.md` "Testing cadence"); the full `scripts/test.sh` runs at phase end.

## Review Focus

1. A ticket file written by hand or by another tool version: extra frontmatter keys, a missing `links:` line, CRLF,
   no trailing newline. Reading never throws; writing keeps every line it doesn't change. Test in Task 2.
2. A partial id that matches two tickets, or none: the same errors as tk (reference §2). Test in Task 2.
3. A dangling dep (a dep id with no ticket): blocks, as in tk; `ticket_show` lists it under Blockers. Test in Task 3.
4. A `dep` that would close a cycle (links are not dependency edges): refused with the cycle named, nothing written. Test in Task 3.
5. `dir` with no `.tickets/`: list/show say so plainly; `create` makes the folder. Test in Task 4.

---

### Task 1: `tool_search` whenever a deferred built-in exists

**Files:** Modify `runtime-js/src/builtins/mcp-http/index.ts` (`syncToolSearch`) and whatever installs built-ins at
boot (`runtime-js/src/harness-adapter.ts`); tests in `runtime-js/test/` and any Rust test that asserts `tool_search`
is absent with no server (`rg -n 'tool_search' core/pidroid-core/tests runtime-js/test`).

**Interfaces:** Produces: `tool_search` is in the agent's tools at boot whenever any registered built-in tool is
`deferred: true` (true from Phase 7b on: `git`); MCP servers no longer decide it.

- [ ] **Step 1:** A test that boots with no MCP server and finds `tool_search` in the tools, and that `tool_search`
  with query `isomorphic-git` loads `git`. Run it; expect FAIL.
- [ ] **Step 2:** Install `tool-search` at boot when any built-in tool is deferred; keep it installed while MCP
  servers come and go. Update tests that asserted its absence.
- [ ] **Step 3:** Run the focused tests (`node --test` for the touched files, the touched Rust tests). Commit.

### Task 2: The tickets library: format, ids and resolution

**Files:** Create `runtime-js/src/builtins/tickets/lib/format.ts`, `lib/ids.ts`, `lib/store.ts`; test
`runtime-js/test/tickets-lib.test.mjs`.

**Interfaces:**
- `type TicketFs = { list(dir): Promise<string[]>; read(path): Promise<string | undefined>; write(path, text):
  Promise<void>; mtime(path): Promise<number | undefined>; mkdir(dir): Promise<void> }`; an adapter over
  `ExecutionEnv` lives in Task 4, a Node one in the tests.
- `parseTicket(text: string): Ticket` and `Ticket` keeping the raw lines; accessors for `id`, `status`, `deps`,
  `links`, `created`, `type`, `priority`, `assignee`, `externalRef`, `parent`, `tags`, `title`, and the body sections
  (description, `## Design`, `## Acceptance Criteria`, `## Notes`).
- `setField(t, key, value)`: tk's `update_yaml_field` semantics (reference §5) but frontmatter only; inserts after the
  first `---` when absent. `newTicket(opts): string` writes exactly tk's `create` layout (§1). `addNote(t, text, now)`
  as §1.
- `prefixFor(dirName: string, ids: string[]): string`, `newId(prefix, taken: Set<string>): string`,
  `resolve(ids: string[], query: string): string` throwing tk's exact error texts (§2).
- `TicketStore(fs, dir)`: `all()`, `get(query)`, `save(ticket)`.

- [ ] **Step 1:** Tests: round-trip of real `.tickets/*.md` from this repo (byte-identical); `newTicket` output for a
  full option set equals the reference's §1 layout byte for byte; prefix table of §2; `resolve` exact-wins, unique
  substring, ambiguous and missing errors; Review Focus 1 inputs. Run; expect FAIL.
- [ ] **Step 2:** Implement. Run `node --test test/tickets-lib.test.mjs` and `npm run typecheck`. Commit.

### Task 3: The tickets library: commands and listings

**Files:** Create `runtime-js/src/builtins/tickets/lib/commands.ts`, `lib/graph.ts`, `lib/render.ts`; tests
`runtime-js/test/tickets-commands.test.mjs` and `runtime-js/test/tickets-parity.test.mjs`.

**Interfaces:**
- Commands on a `TicketStore`, each returning the message tk prints: `create(opts)`, `setStatus(id, s)`, `dep(id,
  dep)`, `undep`, `link(ids)`, `unlink`, `addNote`, `setFields(id, {title?, type?, priority?, tags?, parent?,
  assignee?, externalRef?, description?, design?, acceptance?})` (tk has no command for these; edit the file in tk's
  layout).
- Listings returning both rows (objects) and tk's text: `list(filters)`, `ready(filters)`, `blocked(filters)`,
  `closed({limit, ...filters})`, `show(id)` (with §3's computed sections), `depTree(id, {full})`, `depCycles()`.
- `dep` refuses a change that would make a dependency cycle (`Error: ... would make a dependency cycle:
  a -> b -> a`) and write nothing.

- [ ] **Step 1:** Unit tests per command and listing from the reference's examples, plus Review Focus 3 and 4.
- [ ] **Step 2:** Parity test: for a scripted sequence of commands (create with every option, start, close, reopen,
  dep, undep, link of 3, unlink, add-note twice), run `scripts/tk` with `TICKETS_DIR` on one temp folder and the
  library on another, with the same ids and a fixed clock (pass ids and `now` into the library; for tk, create then
  rename to the same id and rewrite `created`). Compare every file byte for byte and the output of `ls`, `ready`,
  `blocked`, `show`, `dep tree`, `dep tree --full`, `dep cycle` (acyclic case), allowing only the documented
  differences. Skip with a clear message only when `bash` is missing; a failed `scripts/tk` fetch fails the test.
- [ ] **Step 3:** Implement. Run the two test files and `npm run typecheck`. Commit.

### Task 4: The `tickets` built-in: tools, section, skill

**Files:** Create `runtime-js/src/builtins/tickets/index.ts`, `package.json`; modify `runtime-js/src/derived.ts`,
`runtime-js/src/harness-adapter.ts` (register as the `git` built-in is), `runtime-js/src/builtins/git/index.ts` (export
the folders it cloned or worked on in this runtime), `.agents/skills/tickets/SKILL.md` ("Without `scripts/tk`"); test
`runtime-js/test/tickets.test.mjs`.

**Interfaces:**
- `ticket_list {dir, view?: "list"|"ready"|"blocked"|"closed"|"cycles", status?, tag?, type?, parent?, assignee?,
  limit?, json?}`: tk's text rows, or JSON rows when `json` (stands in for `query`). `type` and `parent` filters are
  ours (tk has none).
- `ticket_show {dir, id, tree?: "deps"|"full"}`: tk's `show`, or `dep tree`.
- `ticket_write {dir, action, ...}` with `action` one of `create`, `start`, `close`, `reopen`, `status`, `set`,
  `note`, `dep`, `undep`, `link`, `unlink`; returns tk's message (and the new id for `create`).
- Descriptions name wedow/ticket and `.tickets/` so `tool_search` finds them.
- A one-line prompt section, shown only when a folder the `git` tool worked on in this runtime has `.tickets/`:
  it names the three tools and says to read the repo's `.agents/skills/tickets/SKILL.md` first.
- The skill's "Without `scripts/tk`" section points to the tools instead of hand edits.

- [ ] **Step 1:** Tests with the fake host (`test/fixtures/fake-vfs-host.mjs`): each tool over a VFS folder; the
  declared capabilities; Review Focus 5; the section shows only after a `git` call on a folder with `.tickets/`; the
  tools are deferred. Run; expect FAIL.
- [ ] **Step 2:** Implement. Run the test file, any tests that list built-ins, `npm run typecheck`. Commit.

### Task 5: In the runtime, and on the emulator

**Files:** Create `core/pidroid-core/tests/tickets_tool.rs` (reuse `tests/fixtures/git_server.mjs` from
`git_tool.rs`); modify `ui/integration_test/app_test.dart` (J32's `tool_search` check).

- [ ] **Step 1:** Rust test in the runtime: clone a fixture repo that has `.tickets/`, `ticket_write create`, `start`,
  `dep`, `note`, `ticket_list ready`, then `git add`/`commit`/`push`; the server's repo has the new ticket file in tk's
  layout.
- [ ] **Step 2:** J32 also searches `wedow ticket` and expects `- ticket_list:`.
- [ ] **Step 3:** Run the Rust test (focused nextest). Commit.

### Phase end

Full `scripts/test.sh`; existing emulator journeys. Record decisions in the decisions doc. Close the epic `pid-c59s`
in the last commit, with a note naming the PR.
