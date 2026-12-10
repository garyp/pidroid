# PiDroid v2 Phase 7-0 (Conversation Tree) Implementation Plan

> **Note from Phase 6a:** Phase 6a's `threadOf` (`runtime-js/src/approvals.ts`) returns `api.conversationId`; 7-0's P5/P6 make it read `pidroid.node` (`alt` → `node.thread`) and add the `alt` test (6a P23).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every conversation PiDroid makes becomes a node of one tree that Pi Durable already stores. Any node opens in the conversation page with a breadcrumb to its parent. A fork-then-submit helper is exactly-once across a process kill. Reports from child runs render as cards, an entry's full text can be read for Copy, and the agent learns today's date and time zone.

**Architecture:**

- **Durable stores the edges; PiDroid labels them.** `ConversationRecord.parent` and `.owner` are the edges. Two new documents replace `pidroid.conversations`:
  - `pidroid.tree`, the listable top-level rows;
  - `pidroid.node`, one per conversation: kind, title, request id, thread and the branch index.

  `conversationCreated` writes both in every creating commit. A data directory holding the old document is refused at boot.
- **Forks go through one helper, `forkNode`.** It runs one raw commit in the shape of upstream example 43 (`EX/43` L67–L73):
  1. read the entry and the branch index;
  2. return the existing node for a known request id;
  3. otherwise `tx.forkConversation`, `configure` and label.

  It then submits with a derived request id that Durable dedupes.
- **The feed push carries the node.** It holds the kind, the title, a read-only flag and one `up` crumb, which Rust caps. A `pidroid.report` input entry becomes a new feed role, `report`.
- **A date-granular `clock` system-prompt section,** from a Rust host function. It uses bionic's `localtime_r`, which the `clock_matches_platform` self-test already proves on the emulator.

**Tech Stack:** Rust 1.97.0 (`pidroid-core`; `time` 0.3.55 and `libc` 0.2.191 as pinned; proptest 1.12.0 from Phase 4). Pi Durable **1.8.0**, the pin and npm's latest (`npm view @earendil-works/pi-durable time`: 1.8.0 published 2026-12-03, checked 2026-12-07). Node test runner for `runtime-js`. Flutter 3.50.1, frb 2.13.0. Android: minSdk 36, JUnit 4.13.2. run.cloud CLI `runcloud@0.2.232`. **No new dependency** (P15: no `jiff` in 7-0).

**Spec:** [`2026-12-07-pidroid-v2-conversation-tree-design.md`](../specs/2026-12-07-pidroid-v2-conversation-tree-design.md), "the design" below. Its F1–F3, F8, the 7-0 row of "Phase split" and the 7-0 lines of "Architecture spec updates" bind every task. F4–F7 and Phases 7–9 are out of scope, except where F4 fixes the report entry's kind.

**Abbreviations:**

- `PD` = `runtime-js/node_modules/@earendil-works/pi-durable` (1.8.0); `PDT` = `PD/dist/types.d.ts`; `PDH` = `PD/dist/harness/types.d.ts`; `README` = `PD/README.md`;
- `EX` = `packages/durable/test/examples/` of the upstream clone `/home/user/ext/pi`;
- `RJ` = `runtime-js/src`; `CORE` = `core/pidroid-core`; `SPEC` = `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

**Inputs:**

- `CLAUDE.md`: upstream first, dependencies, the pre-release data policy, the testing cadence, autonomy.
- [Upstream research, section B](../decisions/2026-12-07-upstream-research-phases-5-9.md) (B1, B4, B5).
- [Post-v1 backlog](../decisions/post-v1-backlog.md): "Template variables in custom instructions" (L84–L86), for P15.
- The plans for [2i](2026-12-07-pidroid-v2-phase2i-provider-keys.md), [4](2026-12-07-pidroid-v2-phase4-release-readiness.md), [5](2026-12-07-pidroid-v2-phase5-mcp-oauth.md) and [6](2026-12-07-pidroid-v2-phase6-calendar.md), all **assumed landed** (see [Earlier-phase interfaces](#earlier-phase-interfaces-this-plan-depends-on)).

---

## Upstream verification (2026-12-07)

**Versions:**

- `npm view @earendil-works/pi-durable versions`: the newest is **1.8.0**, so no newer version changes any answer.
- Upstream `main` has moved from the design's 7bfd08b to **e7138f1** (2026-12-07). The only durable commit since is code mode (`3b30863`). `[Unreleased]` in `packages/durable/CHANGELOG.md` holds `api()` and `discoveryCatalog` only.
- `git grep deleteConversations origin/main -- packages/durable/src`: none.
- PR #12562 still has an unmerged `refs/pull/12562/merge` (`git ls-remote`). This session's GitHub API was refused, so its state comes from the refs only.

**The design's claims, checked in the pinned sources.** Every baseline row the design marks "Holds" holds. These matter to 7-0:

| Claim | Where | Result |
|---|---|---|
| `ConversationRecord {id, parent?, owner?}` | `PDT` L419–L432 | Holds |
| `Tx.scanConversations`, `submissionByRequest`, `createConversation`, `forkConversation` | `PDT` L947, L959, L961–L963, L965–L967 | Holds |
| `ConversationQuery` has owner filters only, no parent index | `PDT` L789–L795 | Holds, so PiDroid keeps a branch index |
| `EntryRecord.conversationId` names the writer | `PDT` L445–L448 | Holds |
| `conversationCreated` runs in every create and fork commit, raw `tx.createConversation()` included | `PDH` L741–L746 | Holds, **but "table reads throw `ReadAfterWrite`"** (L744). The hook cannot read `entry(at)` to find the writer: **design defect 1** |
| `fork(at, {ownership, agent?, init?})`; `init` and `agent` in the creating commit; table reads in `init` throw | `PDH` L570–L580, L898; `README` L883, L1013 | Holds. Dedupe needs a read **before** the fork, so the helper uses a raw commit, not `fork()`: **design defect 2** |
| Read-then-create in one commit, then `configure` | `EX/43` L67–L73; `EX/02` L34–L37; `configure` `PD/dist/harness/agent.d.ts` L15 (exported, `PD/dist/index.d.ts` L5) | Holds. The helper copies this pattern |
| A fork keeps the agent as of `at` (`AgentDoc` is rewindable) | `README` L883; `agent.d.ts` L7–L8 | Holds. The helper passes the parent's current model (D3) |
| `submit({requestId})` is idempotent per conversation | `README` L129–L136 | Holds. Request ids may hold `:` (`CHANGELOG` 1.8.0 "Indexed strings": refused only when empty, a lone surrogate or NUL) |
| `continue` answers a context ending in a user message | `PDH` L27–L31, L66–L77 | Holds |
| `SubmissionDraft.entry: InputEntry {kind, data?}`; the kind must not start with `pi.` | `PDH` L19–L26, L57–L58 | Holds. `pidroid.report` is allowed |
| Doc `fork: "initial"` with `history: "latest"` | `PDT` L755–L762; `README` L988 | Holds |
| Detect a document by address without defining it: `Storage.findDocument({kind, scope}, "current")` | `PDT` L1238, L824–L831, L746–L749 | Holds. Used for the old-layout refusal (P10) |
| "A section that returns something different every time, such as the current time, defeats [prompt caching]" | `README` L482 | Holds. P15 makes the clock section date-granular |
| Small line slips | `inspect` is `PDH` L944, not L942 | No effect |

**Time zones (for P15 and for Phase 9):**

- `jiff` 1.1.0 (crates.io, 2026-12-02, about 338 M downloads) reads the zone name from `persist.sys.timezone` (`src/tz/system/android.rs` L14).
- It looks for the concatenated tzdata only at `$ANDROID_ROOT/usr/share/zoneinfo/tzdata` and `$ANDROID_DATA/zoneinfo/current/tzdata` (`src/tz/db/concatenated/enabled.rs` L30–L41). It does not look in the tzdata APEX, `/apex/com.android.tzdata/etc/tz/tzdata`.
- So the design's "reads Android's concatenated tzdata by default" is **unverified on API 36**: **design defect 7**, for Phase 9.
- `TimeZoneDatabase::from_concatenated_path` (`src/tz/db/mod.rs` L397) is the fallback Phase 9 can use.
- 7-0 does not need `jiff`. Bionic's `localtime_r` already gives the offset (`CORE/src/broker/clock.rs` L44–L56), and the `lifecycle` self-test `clock_matches_platform` checks it against Kotlin.

**Upstream to re-read before Task 4** (record any change in the commit message): `PDH` L566–L580 (`ConversationCreateOptions`), L741–L746 (`conversationCreated`), and `EX/43` L60–L90.

---

## Decisions (owner may override)

### The design's open questions that belong to 7-0

Each adopts the design's recommended ruling. Verification proved none wrong. OQ-4 to OQ-18 and OQ-21 belong to Phases 7–9 and are left alone.

| # | Ruling | Cost if wrong |
|---|---|---|
| D1 (OQ-1) | A foundation phase, 7-0, before Phase 7. | Phase 7's review carries list-format work. |
| D2 (OQ-2) | Retry is a fork. `forkNode` forks at the user entry and submits `continue`; an edit forks before it and submits `input`. No `ContextEdit`. | Alternatives cost a conversation each (no deletion yet, F8). |
| D3 (OQ-3) | A fork takes the parent's **current** model and thinking level, from `pi.agent` read in the fork commit and applied with `configure`. | A fork made to compare models needs a model switch first. |
| D4 (OQ-19) | Replace `pidroid.conversations` with `pidroid.tree` plus `pidroid.node`. Old data is refused with "delete the data directory". | Test devices delete their data directory. |
| D5 (OQ-20) | Child runs are not in the list. They open from a report card (7-0), and later from the tool row, the Inbox and the Schedules screen. | A child with no report is reachable only from Phase 7's tool row. |
| D6 (OQ-22) | A report is an input with `entry: {kind: "pidroid.report", data}`, never a text prefix. | None. |

### Planner decisions

| # | Question | Ruling | Cost if wrong |
|---|---|---|---|
| P1 | Who writes the branch index? The hook cannot read `entry(at)` (defect 1). | `forkNode` records each branch under `at` on the **writer's** `pidroid.node` (`tx.entry(at).conversationId`), read before the fork. The hook records no branch. A raw fork by an extension is still a listed `fork` node with its breadcrumb, but it is not in the index. Every PiDroid fork goes through `forkNode`; `debugFork` is removed. | An extension's raw fork never shows in Phase 8's switcher. |
| P2 | Dedupe a fork in the same commit (F3). | One `harness.commit`, in this order: `tx.entry(at)`; read the writer's `pidroid.node` and return the branch with that `requestId`; else `tx.forkConversation`, then `configure`, then the labels (upstream `EX/43` L67–L73). Branch items carry `requestId`, so no other node's document is read. | None. |
| P3 | A fork's title before it has its own message (the design is silent). | The hook copies the parent's title (tree row or node title) into the new node or row. `touch` replaces only `DEFAULT_TITLE`, so a fork keeps the copied title. | A fork looks like its parent in the list until renamed. Its subtitle says "Forked from". |
| P4 | Branch index limits (left to the planner). | At most **64** branches per entry and **256** entries per node. Past either: `LimitExceeded: at most 64 alternatives at one message` (or `… branched messages in one conversation`). | The 65th retry of one message is refused. |
| P5 | Which `pidroid.node` fields 7-0 defines. | `kind`, `title?`, `requestId?`, `parent?`, `owner?` (mirrors of the record, so breadcrumbs read documents only), `thread?`, `hidden?` and `branches`. Phases 7 and 9 add `role?`, `schedule?` and `altOf?` as **optional** fields, which needs no version bump. | A later phase that changes a 7-0 field must bump and refuse old data. |
| P6 | Where `thread` and `current` live (F1 lists `thread` on tree rows that alts never have: **design defect 3**). | `thread` is in `pidroid.node` of an `alt`: the id of its top-level ancestor. `current?` is on that ancestor's tree row. Opening any node of a thread sets `current`, cleared when it is the row itself. The list opens `current`, falling back to the row itself when `current` is gone or hidden. | None. |
| P7 | Hide (F8). | `hidden?` is defined on rows and nodes, and the list push leaves hidden rows out. There is no Hide action until Phase 8. | None. |
| P8 | Read-only child pages. The design says "Stop only", but PiDroid has no per-conversation Stop: only `debugAbort` and the app-wide Task Manager stop (**design defect 4**). | A node is read-only while its `owner` task is live (`harness.getTask`, not terminal). The runtime's `submit` and `retryConversation` refuse it with `ReadOnly: this conversation belongs to a running task`. The composer is replaced by the Copy note. There is no Stop button: a Stop for the parent turn and its children is Phase 7's. The flag is recomputed at each push and on open, never watched. | A read-only page whose owner just ended stays read-only until the next push or reopen. A submit then succeeds, so nothing is lost. |
| P9 | Breadcrumb shape (F2). | One `up` crumb, never a chain: `fork` → its `parent`; `alt` → its `thread`; `child`, `subagent` and `scheduled` → the owner's conversation. Labels are in Copy. A tap opens that conversation; scrolling to the owning entry is Phase 8's (the switcher's scroll anchoring). `fork` rows are listed **and** get the crumb. | A deep child shows only its nearest ancestor. |
| P10 | How to detect old data without defining the old document. | Before `Harness.open`, `storage.findDocument({kind: "pidroid.conversations", scope: {kind: "session"}}, "current", …)`, the upstream Storage read (`PDT` L1238). If found: `the agent's storage uses an older conversation list (pidroid.conversations); there is no migration before release, so delete the data directory and start again`. The root check stays and now reads `pidroid.tree`. | None. |
| P11 | `act_` ids (F3). | Rust validates `^act_[0-9a-f]{16}$` (`valid_action_id`) and mints them with `prefixed_id("act_")` (`action_id()`, used from Phase 8). The submission id is `<requestId>:submit`. Journeys and self-tests pass fixed ids. | None. |
| P12 | Reconcile at boot (F3). | None runs. A node left without its submission is finished by the next `forkNode` call with the same id, or stays an empty alternative. | An interrupted retry shows an empty alternative until tapped again. |
| P13 | Report data (F4 has `{from, kind, status}`, but the card needs the child's title, and feed shaping is synchronous: **design defect 6**). | `data: {from, kind, status, reason?, title}`. `from` is a decimal conversation id, `kind` is a `NodeKind`, `status` is `answered` or `unanswered`, `reason` is at most 64 characters, `title` at most 200 bytes. The card's body is the input's user text (`MAX_UI_TEXT`). Rust drops `from` when it is not a visible conversation id, and the card then has no Open. The design's "Feed: unchanged in kind" no longer holds: the feed gains the role `report`. | None. |
| P14 | `entryText` (Copy). | `entryText(conversationId, entryId)` returns the entry's text blocks joined as the feed joins them, but **uncut**. It covers user, user-input, report and assistant entries (an assistant entry gives its answer text, not its thinking). Anything else: `invalid: not a message`. Rust caps it at **8 MiB** (`MAX_ENTRY_TEXT`, the export's cap): `LimitExceeded: …`. The frb `entry_text` lands now; the Copy button is Phase 8's. | None. |
| P15 | **The agent does not know the date** (Phase 6 P8). Does 7-0 own it? Template variables? | **7-0 owns it,** because every phase and conversation needs it, and Phase 9 needs it first. It is a **date-granular** `clock` section (`README` L482: a per-request time defeats prompt caching): `Today's date on the user's phone: <Weekday>, <YYYY-MM-DD>. Time zone: <IANA name> (UTC±HH:MM).` The name is left out when unknown. The section is rendered from the Rust host function `clock_today`: `Clock::now_ms` and `local_offset_secs` (bionic `localtime_r`), and the name from `persist.sys.timezone` (Android) or `TZ` / the `/etc/localtime` link (desktop), checked against `^[A-Za-z0-9_+\-/]{1,64}$`. **Template variables are deferred:** the backlog says "The exact design is open", and one fixed section covers the need without a template language. The time of day is not in the prompt. | One prompt-cache miss per conversation per local day (the section changes at midnight). An owner who wanted `{{date}}` in instructions gets it later as an addition. |
| P16 | Journey ids and count. | **J52, J53**, after Phase 6's J51. Both are happy paths. The `ui` count goes from 42 to **44**. The kill test is a self-test (P17), not a journey. | About 1.5 minutes per `ui` run. |
| P17 | Where the "kill mid fork-then-submit" exit test lives. | Desktop: `fork_then_submit_survives_restart` (Task 4) stops after the fork commit, shuts the app down and reopens it. Emulator: `tree_kill_mid_fork` in the `lifecycle` suite really kills the process, before `kill_resume_via_alarm` (Task 9). | None. |
| P18 | Class A and E (Phase 4 Decision 29). | `clock_today` takes no arguments and sends nothing out, so there is **no class A exit**; this is recorded in `SPEC` §10. Class E: `decoders_never_panic` already enumerates every host function. 7-0 adds `tree_push_caps`, a proptest over the changed `ui_conversation` and `ui_conversations` parsers (Task 3). | None. |
| P19 | Rename the built-in? | No. The `conversation-meta` built-in keeps its name and directory, and its contents are replaced. | A name that undersells the module. |
| P20 | `run_failed` requires the conversation to be listed (`agent.rs` `run_failed_fn`). | Unchanged in 7-0: a child's failed run adds no notice. Phase 7 decides how child failures are noticed. | None in 7-0: no child runs a model on its own yet. |
| P21 | Fork points. | `at` must be a user, user-input or report entry, or an assistant entry with no tool calls. Anything else: `invalid: not a fork point`. `submit: continue` needs a user, user-input or report entry. `kind: "fork"` takes no `submit`. | None. |
| P22 | The frb surface in 7-0. | `UiConversationMeta.{kind, forked_from, open_id}`, `UiConversation.node`, `UiItemKind::Report` and `UiItem.report`, and `entry_text`. **Not** `fork_node`: Phase 8 adds it with its buttons. | None. |

### Earlier-phase interfaces this plan depends on

The plan assumes 2i, 4, 5 and 6 have landed. It uses these and nothing else from them. If one is missing when its task starts, the implementer stops and reports.

- **Phase 4 Task 3:** `crate::runtime::{json_host_fn, HostFn}`, used by `clock_today_fn`.
- **Phase 4 Task 16:**
  - `CORE/tests/adversarial_boundary.rs`, with `decoders_never_panic` enumerating the `HostTable` (so `clock_today` is covered unchanged);
  - proptest 1.12.0 as a dev-dependency.
- **Phase 4 Task 18:** `SPEC` §10's class list and the Phases 5–10 rule, which Task 11 extends.
- **Phase 6:**
  - J49–J51 and the `ui` count of 42;
  - the `calendar` built-in, installed after `device`. `clock` goes after `user-instructions`, so the two do not conflict;
  - Phase 6's Known gap "the agent learns today's date only from a calendar answer" (P8 there), which Task 7 closes. The calendar tool descriptions stay as they are.
- **Phase 5, 2i:** nothing beyond the journey count, which Phase 6 carries.

---

## Global Constraints

### Carried

- **Plans 1a–6's Global Constraints apply unchanged:**
  - exact pins;
  - Rust is built from `core/`;
  - run.cloud API 36 through the `runcloud` CLI, never the MCP upload tools (`CLAUDE.md`);
  - no data enums or `u64` in the frb API;
  - the committed frb output is regenerated (`cd ui && flutter_rust_bridge_codegen generate`).
- **Commits name every touched file by explicit path,** never `git add -A`. Other agents work on this branch. Every commit message ends with exactly:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UCJ3BEvm8CKanFQsWqijrP
  ```
- **Testing cadence:** each task runs only the tests in its steps. Two exceptions:
  - Task 9 runs the emulator `lifecycle` suite, its own evidence;
  - `scripts/test.sh` and the `ui` and `all` suites run only in Task 11.
- **Environment:**
  - Rust: `export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`.
  - Flutter, Gradle, `scripts/test.sh` or the emulator: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
- **Test-hook tests:** `CORE/tests/conversations.rs` already has `required-features = ["test-hooks"]`. Run it with `cd core && cargo nextest run -p pidroid-core --features test-hooks --test conversations`.
- **Rebuilt runtime:** after any `runtime-js/src` change, `cd runtime-js && npm run build` before a Rust test, and commit the files `git status` lists under `runtime-js/dist`.
- **Review order:** the whole-branch review and its fix wave run after Task 10, before Task 11.

### From the design (verbatim values)

- **No tree store of our own beside Durable's:** the edges stay in `ConversationRecord`. The documents only mirror and label them, written in the creating commit.
- **No custom SQL purge and no deletion** (F8, research B4).
- **No migration code:** `pidroid.conversations` is refused. `pidroid.tree` and `pidroid.node` start at version 1.
- **Root stays hidden** and refused. Rust's id checks are unchanged.
- **Top-level rows keep the cap of 500**, dropping the oldest unpinned (`MAX_CONVERSATIONS`).
- **Nothing in 7-0 runs a child or a schedule.** The debug hooks only make nodes.

### Values

| What | Value |
|---|---|
| Node kinds | `chat`, `fork`, `alt`, `subagent`, `scheduled`, `child`; top-level: `chat`, `fork` |
| Default kind from the record | `owner` → `child`; else `parent` → `fork`; else `chat` |
| `pidroid.tree` | session scope, version 1, `{items: TreeRow[]}`, at most 500 rows |
| `pidroid.node` | conversation scope, version 1, `history: "latest"`, `fork: "initial"` |
| Branches | 64 per entry, 256 entries per node (P4) |
| Action ids | `^act_[0-9a-f]{16}$`; submission `<id>:submit` |
| Titles | 200 bytes, cleaned as today (`clean_title`) |
| Report `reason` | at most 64 characters, card-unsafe characters removed |
| `entryText` | at most 8 MiB (`MAX_ENTRY_TEXT`) |
| Zone name | `^[A-Za-z0-9_+\-/]{1,64}$`, else left out |
| Journeys | J52, J53; `ui` count 44 |

### Copy

| Where | Text |
|---|---|
| Old-layout refusal | `the agent's storage uses an older conversation list (pidroid.conversations); there is no migration before release, so delete the data directory and start again` |
| Read-only refusal (runtime) | `ReadOnly: this conversation belongs to a running task` |
| Read-only note (replaces the composer) | `This conversation belongs to a task in "<up title>". You can write here once that task ends.` |
| List subtitle of a `fork` row | `Forked from <parent title> · <relative time>` |
| Crumbs (`up`) | fork `Forked from <title> ›`; alt `Alternative of <title> ›`; child `Child of <title> ›`; subagent `Subagent of <title> ›`; scheduled `Scheduled from <title> ›` |
| Report card | heading `Report from <title>`; status `Answered` or `Not answered: <reason>`; button `Open` |
| Clock section (tag `clock`) | `Today's date on the user's phone: Monday, 2026-12-07. Time zone: Europe/Berlin (UTC+01:00).` Without a name: `Time zone: UTC+01:00.` |
| Fork-point refusal | `invalid: not a fork point` |
| Branch limits | `LimitExceeded: at most 64 alternatives at one message`; `LimitExceeded: at most 256 branched messages in one conversation` |

## Review Focus

These are the conditions the design implies but its tests do not pin, most likely first. Each has a test in the task that owns the code.

1. **A retry inside a branch at an entry the branch inherited.** Branch B forks A at e5; a retry in B at e3 (written by A) must group with A's alternatives at e3, not with B's own. *Task 4: `branch_recorded_at_writer`.*
2. **A fork before its first own message.** It shows its parent's title in the list and header, never `New conversation`. *Task 1: `fork_title_from_parent`.*
3. **A restart with a child selected.** Rust restores a selection that is not a listed row. Boot must reopen that node when its `pidroid.node` exists, and fall back to the newest row when it does not. *Task 2: `boot_restores_node_selection`.*
4. **The local day near midnight in far zones.** At 23:30 UTC with offset +14:00 the date is the next day; with −12:00 it is the same day. A zone with no name shows the offset only. *Task 7: `today_uses_local_midnight`, `zone_name_absent`.*
5. **A report naming a bad `from`** (root, `0`, a non-number or 40 digits). It renders without Open and never fails the push. *Task 5: `report_bad_from_dropped`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `RJ/builtins/conversation-meta/index.ts`, `runtime-js/test/conversation-meta.test.mjs` | the two documents, the hook, labels, branches, titles, the list push | 1 |
| `RJ/harness-adapter.ts`, `RJ/entry.ts`, `CORE/src/ui/conversation.rs` (list rows), `CORE/src/ui/api/types.rs`, `CORE/src/frb_generated.rs`, `ui/lib/src/rust/**`, `CORE/tests/conversations.rs` | old layout refused, any node opens, read-only, `current`, list fields | 2 |
| `RJ/conversation-tree.ts` (new), `RJ/ui-feed.ts`, `CORE/src/ui/conversation.rs` (`FeedNode`), the `UiConversation` assembly (`grep -rn "UiConversation {" core/pidroid-core/src`), `CORE/src/ui/api/types.rs`, frb files, `CORE/tests/conversations.rs`, `CORE/tests/adversarial_boundary.rs` | the node header in the feed | 3 |
| `RJ/conversation-tree.ts`, `RJ/harness-adapter.ts`, `RJ/entry.ts`, `CORE/src/agent.rs`, `CORE/src/ui/app.rs`, `CORE/src/jni/debug.rs`, `CORE/tests/conversation_tree.rs` (new), `CORE/Cargo.toml` | `forkNode`, action ids, the restart test | 4 |
| `RJ/ui-feed.ts`, `RJ/harness-adapter.ts`, `RJ/entry.ts`, `CORE/src/ui/conversation.rs` (`FeedEntry::Report`), the item assembly, `CORE/src/ui/api/types.rs`, `CORE/src/jni/debug.rs`, frb files, `runtime-js/test/ui-feed.test.mjs`, `CORE/tests/conversation_tree.rs` | report entries; the `childNode` and `postReport` ops | 5 |
| `RJ/conversation-tree.ts`, `RJ/harness-adapter.ts`, `RJ/entry.ts`, `CORE/src/agent.rs`, `CORE/src/ui/{app.rs,api/mod.rs}`, frb files, `CORE/tests/conversation_tree.rs` | `entryText` | 6 |
| `CORE/src/broker/clock.rs`, `CORE/src/agent.rs`, `CORE/src/jni/debug.rs`, `RJ/builtins/clock/{index.ts,package.json}` (new), `RJ/harness-adapter.ts`, `runtime-js/dist/builtins.json`, `runtime-js/test/clock.test.mjs` (new), `CORE/tests/conversation_tree.rs` | the date section | 7 |
| `ui/lib/shell.dart`, `ui/lib/shell_drawer.dart`, `ui/lib/conversation/{conversation_list_page.dart,conversation_page.dart,node_crumb.dart (new),report_card.dart (new)}`, `ui/lib/composer.dart`, `ui/test/{fake_gateway.dart,chat_fixtures.dart,conversation_test.dart,conversation_list_test.dart,shell_test.dart,composer_test.dart}` | list rows, the crumb, read-only, the report card | 8 |
| `ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt` | `tree_kill_mid_fork`, `clock_today_matches_kotlin` | 9 |
| `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md` | J52, J53 | 10 |
| `docs/testing/user-journeys.md`, `SPEC`, this plan, `docs/superpowers/plans/2026-12-07-pidroid-v2-phase7-0-conversation-tree-rulings.md` (new) | phase end | 11 |

---

### Task 1: `pidroid.tree`, `pidroid.node` and the creation hook (F1, D4, P3, P5–P7)

**Files:**
- Modify: `RJ/builtins/conversation-meta/index.ts` (contents replaced; name kept, P19).
- Test: `runtime-js/test/conversation-meta.test.mjs` (rewritten; its title tests stay).

**Interfaces:**
- **Consumes:** `defineDoc`, `ROOT_CONVERSATION_ID`, `Tx`, `ConversationRecord`.
- **Produces:**
  - Types:
    - `type NodeKind = "chat" | "fork" | "alt" | "subagent" | "scheduled" | "child"`;
    - `type TreeRow = { id: string; title: string; createdMs: number; updatedMs: number; pinned: boolean; kind: "chat" | "fork"; parentId?: string; current?: string; hidden?: true }`; `type Tree = { items: TreeRow[] }`;
    - `type Branch = { id: string; kind: "alt" | "fork"; requestId?: string }`;
    - `type NodeState = { kind: NodeKind; title?: string; requestId?: string; parent?: { conversationId: string; at: string }; owner?: { conversationId: string; taskId: string }; thread?: string; hidden?: true; branches: Record<string, Branch[]> }`.
  - Documents:
    - `TreeDoc = defineDoc<Tree>({kind: "pidroid.tree", version: 1, scope: "session", …})`, with `checkpointWhen` every 64 deltas, as today;
    - `NodeDoc = defineDoc<NodeState>({kind: "pidroid.node", version: 1, scope: "conversation", history: "latest", fork: "initial", initial: () => ({kind: "chat", branches: {}}), …})`.
  - Constants: `MAX_BRANCHES_PER_ENTRY = 64`, `MAX_BRANCH_ENTRIES = 256`, plus today's `DEFAULT_TITLE`, `MAX_CONVERSATIONS`, `TITLE_CHARS` and `MAX_TITLE_BYTES`.
  - Functions:
    - `isTopLevel(kind: NodeKind): boolean`;
    - `defaultKind(record: ConversationRecord): NodeKind`;
    - `treeConversationCreated(tx: Tx, record: ConversationRecord): Promise<void>`. Root is skipped. It writes `NodeDoc` with the default kind, the `parent`/`owner` mirrors and the parent's title (P3, read from the parent's tree row or node). A top-level kind also gets a `TreeRow` with `parentId` for a fork, trimmed to 500. It performs **no table read**.
    - `labelNode(tx: Tx, id: string, label: { kind: NodeKind; title?: string; requestId?: string; thread?: string }): Promise<void>`. A non-top-level kind removes the node's tree row.
    - `recordBranch(tx: Tx, writerId: string, at: string, branch: Branch): Promise<void>`, which throws the P4 Copy errors;
    - `findBranch(tx: Tx, writerId: string, at: string, requestId: string): Promise<string | undefined>`;
    - `touch(tx, id, text, now?)`: a listed row's title and `updatedMs`; otherwise the node's `title` while it is unset or `DEFAULT_TITLE`;
    - `setMeta`: unchanged semantics, rows only;
    - `setCurrent(tx: Tx, rowId: string, id: string): Promise<void>`: sets `current`, or clears it when `id === rowId`;
    - `titleOf(tx: Tx, id: string): Promise<string>`;
    - `listItems(tree: Tree): ListItem[]`, the push rows, where `ListItem = { id, title, createdMs, updatedMs, pinned, kind, forkedFrom?: string, open: string }`:
      - hidden rows are left out;
      - `forkedFrom` is the parent row's title when listed;
      - `open` is `current` when that row-or-node is not hidden, else `id`. Node hiding is checked by the adapter, which passes a set.
    - `watchConversations` and `newest`, ported to `TreeDoc`.
  - The old `ConversationsDoc` and the old `conversationCreated` stay exported, so the adapter still compiles. The new hook is exported as `treeConversationCreated` until Task 2 wires it in, renames it `conversationCreated` and deletes the old code. Between Tasks 1 and 2 the runtime typechecks but its list is mid-switch (`touch` and `setMeta` already write `pidroid.tree`); no Rust test runs in between.

- [ ] **Step 1: Write the failing tests** (fake `tx` keyed by token kind and conversation id):
  - `hook_writes_node_and_row`: an ownerless record without a parent gives node `{kind:"chat", branches:{}}` and one `chat` row titled `New conversation`.
  - `hook_fork_row_has_parent`: `{parent:{conversationId:2, at:7}}` gives node `kind:"fork"`, `parent:{conversationId:"2",at:"7"}`, and a row with `kind:"fork"` and `parentId:"2"`.
  - `hook_child_not_listed`: `{owner:{conversationId:2,taskId:9}}` gives node `kind:"child"` with its `owner` mirror and no row.
  - `hook_skips_root`.
  - `fork_title_from_parent` (Review Focus 2): with parent row title `Plan the trip`, the fork's row title is `Plan the trip`. A later `touch` with `other text` keeps it.
  - `label_alt_removes_row`: `labelNode(…, {kind:"alt", thread:"2", requestId:"act_…"})` removes the fork row and sets `thread` and `requestId`.
  - `branches_cap`: the 65th `recordBranch` at one entry and the 257th entry both throw the Copy texts. `findBranch` finds an id by `requestId`.
  - `list_items_fields`:
    - hidden rows are absent;
    - `forkedFrom` is the parent's title;
    - `open` falls back to `id` when `current` is hidden.
  - `row_cap_500` (the existing trim, ported).
  - The existing `title_*` and `clean_title_*` tests, unchanged.
- [ ] **Step 2: Run and confirm they fail.** `cd runtime-js && node --test test/conversation-meta.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces above.
- [ ] **Step 4: Run** the Step 2 command and `npm run typecheck`. Expected: PASS.
- [ ] **Step 5: Commit** `git add runtime-js/src/builtins/conversation-meta/index.ts runtime-js/test/conversation-meta.test.mjs && git commit -m "feat(runtime): pidroid.tree and pidroid.node replace the conversation list document"` (footer).

---

### Task 2: The adapter: old layout refused, any node opens, read-only, `current`, list fields (F1 "Opening any node", P6, P8, P10)

**Files:**
- Modify:
  - `RJ/harness-adapter.ts`: boot, `conversationFor`, `submit`, `retryConversation`, `selectConversation`, `exportMarkdown`, `setConversationMeta`, `debugSetConversationRows` → `debugSetTreeRows`, and the list push's hidden set;
  - `RJ/entry.ts`: the renamed export;
  - `CORE/src/ui/conversation.rs`: `ConversationRow` and `parse_conversations`;
  - `CORE/src/ui/api/types.rs`: `UiNodeKind`, `UiConversationMeta`;
  - frb: `CORE/src/frb_generated.rs`, `ui/lib/src/rust/**`.
- Test: `CORE/tests/conversations.rs`; the `ui/conversation.rs` `mod tests`.

**Interfaces:**
- **Consumes:** Task 1's documents and functions.
- **Produces:**
  - `treeConversationCreated` becomes `conversationCreated`; the old `ConversationsDoc` and its helpers are deleted.
  - Boot runs the P10 check before `Harness.open`, then the root check on `TreeDoc`. Selection restore accepts any id whose `NodeDoc` exists (`harness.snapshot(NodeDoc, id)`), then falls back to `newest(tree)`, then creates.
  - `conversationFor(id)` accepts any non-root conversation whose `NodeDoc` exists. Otherwise `NotFound: …` as today.
  - `async function readOnly(c: Conversation): Promise<boolean>`: the node has `owner` and `harness.getTask(owner.taskId)` is live. `submit` and `retryConversation` throw the Copy `ReadOnly: …` before any commit.
  - `selectConversation(id)` also commits `setCurrent(thread or row, id)` when the node is an `alt` or a row with `current`, and only when the value changes.
  - The list push sends `listItems` with node hiding resolved.
  - Rust:
    - `pub enum UiNodeKind { Chat, Fork, Alt, Subagent, Scheduled, Child }`, with `parse(&str) -> Option<Self>`;
    - `UiConversationMeta` gains `kind: UiNodeKind` (only `Chat` or `Fork` are accepted in a list row; anything else is `BadHandle`), `forked_from: Option<String>` (cleaned with `clean_title`) and `open_id: String` (valid and visible, else the row's own id).
    - `ConversationRow` gains `kind`, `forkedFrom?` and `open`. `deny_unknown_fields` stays.
  - Test-only exports (in `entry.ts`):
    - `debugForkNewest(conversationId?: string): Promise<string>`, a plain `conversation.fork` at the newest entry, standing in for the removed `debugFork` until Task 4 deletes it;
    - `debugHideNode(id: string): Promise<void>`, which sets `hidden` on the node (and on its row, if any);
    - `debugWriteLegacyListDoc(): Promise<void>`, which commits a session document of kind `pidroid.conversations` (a throwaway `defineDoc` inside the hook);
    - `debugSetTreeRows(ids: string[])`, the renamed `debugSetConversationRows`.

- [ ] **Step 1: Write the failing tests.**
  - In `conversations.rs`:
    - `fork_listed_child_opens` replaces `fork_is_listed_task_owned_is_not`. It forks through `debugForkNewest` (Task 4 moves it to `fork_node`). The fork row has `kind == Fork` and `forked_from == Some("write it")`. The task-owned child is not listed, and `open_conversation(&owned)` now succeeds.
    - `old_layout_refused`: boot with a data dir whose storage has a `pidroid.conversations` document gives the Copy refusal. Build it with a one-off `debugWriteLegacyListDoc` hook that commits a raw document of that kind.
    - `boot_restores_node_selection` (Review Focus 3): select the child, restart, and the feed shows the child. After the child's node is hidden with `debugHideNode`, a restart shows the newest row.
    - `read_only_child_refuses_submit`: while the owner call is parked, a submit to the child gives `ReadOnly`. After the card is denied and the call ends, the submit is answered.
    - The existing tests ported to `debugSetTreeRows`; `listed_root_refused` unchanged in meaning.
  - In `ui/conversation.rs` tests:
    - `list_row_fields`: `kind:"fork"` with `forkedFrom` parses;
    - `kind:"alt"` in a list row → `BadHandle`;
    - a bad `open` → `open_id` falls back to the row id.
- [ ] **Step 2: Run and confirm they fail.** `cd runtime-js && npm run build && cd ../core && cargo nextest run -p pidroid-core --features test-hooks --test conversations && cargo nextest run -p pidroid-core --lib ui::conversation`. Expected: FAIL.
- [ ] **Step 3: Implement,** then `cd ui && flutter_rust_bridge_codegen generate`.
- [ ] **Step 4: Run** the Step 2 commands, `cd runtime-js && npm test && npm run typecheck`, and `cd ui && flutter analyze`. Expected: PASS, no issues. Fix Dart call sites that construct `UiConversationMeta` (`ui/test/fake_gateway.dart`, `ui/test/chat_fixtures.dart`) with `kind: UiNodeKind.chat, openId: id`.
- [ ] **Step 5: Commit** `git add runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts core/pidroid-core/src/ui/conversation.rs core/pidroid-core/src/ui/api/types.rs core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/conversations.rs ui/test/fake_gateway.dart ui/test/chat_fixtures.dart`, plus the files `git status` lists under `runtime-js/dist` and `ui/lib/src/rust`, `&& git commit -m "feat(runtime): any tree node opens; old conversation lists are refused; child runs are read-only"` (footer).

---

### Task 3: The node in the feed push: kind, title, read-only and the `up` crumb (F2 header, P9, P18)

**Files:**
- Create: `RJ/conversation-tree.ts`.
- Modify:
  - `RJ/ui-feed.ts`: the push carries `node`;
  - `RJ/harness-adapter.ts`: passes `nodeHeader` to the feed;
  - `CORE/src/ui/conversation.rs`: `FeedNode`, `FeedCrumb`, `UiPush.node`;
  - the code that assembles `UiConversation` from `UiPush` (`grep -rn "UiConversation {" core/pidroid-core/src`);
  - `CORE/src/ui/api/types.rs`: `UiNode`, `UiCrumb`, `UiConversation.node`;
  - frb files.
- Test: `CORE/tests/conversations.rs`, `CORE/tests/adversarial_boundary.rs`, `runtime-js/test/ui-feed.test.mjs`.

**Interfaces:**
- **Consumes:** Task 1's `NodeDoc`, `TreeDoc` and `titleOf`; Task 2's `readOnly`.
- **Produces:**
  - `conversation-tree.ts`:
    - `type FeedCrumb = { id: string; kind: NodeKind; title: string }`;
    - `type FeedNode = { kind: NodeKind; title: string; readOnly: boolean; up?: FeedCrumb }`;
    - `nodeHeader(h: Harness, id: ConversationId): Promise<FeedNode>`, per P9. It reads documents only; `readOnly` comes from `getTask`.
  - `ui-feed.ts`: `startUiFeed` and `switchUiFeed` take a `header: (id) => Promise<FeedNode>`. Every push (`ui_conversation`) carries `node`, computed once per selection and again on each push that has `entries`.
  - Rust:
    - `FeedNode { kind, title, read_only, up: Option<FeedCrumb> }`, and `FeedCrumb { id, kind, title }`, both `deny_unknown_fields`;
    - an unknown `kind` → `BadHandle`; titles go through `clean_title`; a crumb with an invalid or root id is dropped;
    - `UiPush.node: FeedNode` is required.
  - `pub struct UiNode { pub kind: UiNodeKind, pub title: String, pub read_only: bool, pub up: Option<UiCrumb> }` (`Default`: `Chat`, empty, false, `None`), `pub struct UiCrumb { pub id: String, pub kind: UiNodeKind, pub title: String }`, and `UiConversation.node: UiNode`.

- [ ] **Step 1: Write the failing tests.**
  - `ui-feed.test.mjs` `push_carries_node`: a fake header's value appears in every push.
  - `conversations.rs`:
    - `fork_header_crumb`: opening the fork gives `node.kind == Fork` and `up == Some({id: FIRST, kind: Chat, title: <FIRST's title>})`;
    - `child_header_read_only`: the parked child gives `kind == Child`, `read_only == true`, and `up.id` the owner's conversation. After the call ends and the next push arrives, `read_only == false`.
  - `adversarial_boundary.rs` `tree_push_caps` (P18), a proptest with 512 cases, with the doc line "the tree fields of a feed or list push never panic and never pass an unbounded or unsafe title, an unknown kind or a root id". For arbitrary `node` and row objects (titles from ASCII, U+0000–U+001F, U+202E, emoji and 10 KiB runs; ids from digits, `0`, `1`, 40 digits and text), assert for any `Ok`:
    - titles ≤ 200 bytes with no card-unsafe character;
    - kinds are known;
    - no crumb or `open_id` is root or malformed.
- [ ] **Step 2: Run and confirm they fail.** `cd runtime-js && node --test test/ui-feed.test.mjs && npm run build && cd ../core && cargo nextest run -p pidroid-core --features test-hooks --test conversations --test adversarial_boundary`. Expected: FAIL.
- [ ] **Step 3: Implement,** then regenerate frb.
- [ ] **Step 4: Run** the Step 2 commands, `--lib ui`, and `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit** `git add runtime-js/src/conversation-tree.ts runtime-js/src/ui-feed.ts runtime-js/src/harness-adapter.ts runtime-js/test/ui-feed.test.mjs core/pidroid-core/src/ui/conversation.rs core/pidroid-core/src/ui/api/types.rs core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/conversations.rs core/pidroid-core/tests/adversarial_boundary.rs`, plus the assembly file, `runtime-js/dist` and `ui/lib/src/rust` files, `&& git commit -m "feat(ui-api): each pushed conversation names its node kind, title, read-only state and parent"` (footer).

---

### Task 4: `forkNode`, action ids and a fork that survives a restart (F3, D2, D3, P1, P2, P11, P12, P17, P21)

**Files:**
- Create: `CORE/tests/conversation_tree.rs` (`[[test]] name = "conversation_tree" required-features = ["test-hooks"]` in `CORE/Cargo.toml`).
- Modify:
  - `RJ/conversation-tree.ts`: `forkNode`;
  - `RJ/harness-adapter.ts`: exports, `debugForkNewest` removed;
  - `RJ/entry.ts`;
  - `CORE/src/agent.rs`: `Agent::fork_node`;
  - `CORE/src/ui/app.rs`: `App::fork_node`, `valid_action_id`, `action_id`;
  - `CORE/src/jni/debug.rs`: the `forkNode` and `treeProbe` ops;
  - `CORE/tests/conversations.rs`: `fork_listed_child_opens` and `fork_header_crumb` switch from `debugForkNewest` to `App::fork_node`, and `debugForkNewest` is deleted.

**Interfaces:**
- **Consumes:** Task 1's `findBranch`, `recordBranch`, `labelNode` and `NodeDoc`; `configure` and `AgentDoc` from Pi Durable.
- **Produces:**
  - `type ForkSubmit = { type: "continue" } | { type: "input"; content: string }`.
  - `forkNode(h: Harness, a: { conversationId: string; at: string; requestId: string; kind: "fork" | "alt"; submit?: ForkSubmit }): Promise<{ conversationId: string; created: boolean; submitted: boolean }>`:
    1. `conversationFor(parent)`, read-only refused (P8);
    2. one `h.commit`, in this exact order: `tx.entry(at)` (absent → `NotFound: …`; P21 checks, `invalid: not a fork point`); the writer is `entry.conversationId`; `findBranch(writer, at, requestId)` → return `{created: false}` when found; the parent's current `AgentDoc` model and `thinkingLevel`; `tx.forkConversation(parent, at, {ownership: {kind: "ownerless"}})`; `configure(tx, id, {model, thinkingLevel})`; `labelNode(tx, id, {kind, requestId, thread})`, where `thread` is the parent row id, or the parent's `thread` when the parent is an `alt`; `recordBranch(tx, writer, at, {id, kind, requestId})`;
    3. unless `debugStopAfterFork` is set: when `submit` is given, `conversation.submit({...submit, requestId: requestId + ":submit"})`, and wait as `submit` does (`outcomeOf`).
  - Test-only `debugStopAfterFork(on: boolean): void`, and `debugTreeProbe(writerId: string, at: string, requestId: string): Promise<{ nodes: number; submitted: boolean; ownEntries: number }>`:
    - `nodes` counts branches with that id;
    - `submitted` = `submissionByRequest(node, id + ":submit")` exists;
    - `ownEntries` counts the node's entries whose `conversationId` is the node.
  - Rust:
    - `pub fn valid_action_id(id: &str) -> bool`; `pub fn action_id() -> Result<String, AppError>`;
    - `pub enum ForkKind { Fork, Alt }`; `pub enum ForkSubmit { Continue, Input(String) }` (Rust-internal; not on frb, P22);
    - `pub struct ForkedNode { pub conversation_id: String, pub created: bool, pub submitted: bool }`;
    - `Agent::fork_node(&self, conversation_id: &str, at: &str, request_id: &str, kind: ForkKind, submit: Option<ForkSubmit>) -> Result<ForkedNode, AgentError>`;
    - `App::fork_node(...)` with the same parameters. It validates `visible_conversation_id`, `valid_entry_id` and `valid_action_id`; any failure is `AppError::Invalid`, and the agent is not called.
  - jni debug ops:
    - `forkNode {conversationId?, at: "newest" | "newestUser" | <id>, kind, requestId, submit?: "continue" | {input}, stopAfterFork?: bool}`. It resolves `at` through `debugNewestEntry(conversationId, role?)`, calls `debugStopAfterFork`, then `App::fork_node`;
    - `treeProbe {writer, at, requestId}`.

- [ ] **Step 1: Write the failing tests** in `conversation_tree.rs` (mock: the hello fixture):
  - `alt_continue_answers_once`: after `hello`, `fork_node(FIRST, <user entry>, "act_00000000000000a1", Alt, Some(Continue))`:
    - the result is `created`, `submitted`;
    - the alt's transcript is the parent's user entry plus one answer;
    - the alt is not listed, and the parent's row is unchanged.
  - `same_id_dedupes`: the same call again gives the same id with `created: false`. The probe gives `nodes 1` and `ownEntries 1`.
  - `fork_then_submit_survives_restart` (P17):
    - `debugStopAfterFork(true)`, then a fork gives `submitted: false`;
    - `shutdown`, then `app_opened`;
    - the same call gives `created: false`, `submitted: true`;
    - the probe gives `nodes 1`, `submitted true`, and `ownEntries 1` once answered.
  - `branch_recorded_at_writer` (Review Focus 1): B = fork of FIRST at its newest entry. An alt of B at FIRST's user entry is in FIRST's `branches[<user entry>]`, next to an alt made from FIRST directly, and B's `branches` is empty.
  - `fork_takes_current_model`: change FIRST's model with `configure_conversation`, then a fork's `pi.agent` model is the new one (`debugConfiguredModel`).
  - `fork_point_rules` (P21):
    - an assistant entry with tool calls → `invalid: not a fork point`;
    - `Continue` at an assistant entry → refused;
    - `kind: Fork` with `submit` → refused.
  - `action_id_grammar`:
    - `act_` + 16 lowercase hex → accepted;
    - 15 digits, uppercase, `ui_…` → `Invalid`, and the agent is not called (the transcript is unchanged);
    - `action_id()` matches the grammar.
- [ ] **Step 2: Run and confirm they fail.** `cd runtime-js && npm run build && cd ../core && cargo nextest run -p pidroid-core --features test-hooks --test conversation_tree`. Expected: FAIL.
- [ ] **Step 3: Implement.** Re-read the upstream items in the header first.
- [ ] **Step 4: Run** the Step 2 command and `--test conversations`, plus `cd runtime-js && npm test && npm run typecheck`. Expected: PASS.
- [ ] **Step 5: Commit** `git add runtime-js/src/conversation-tree.ts runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts core/pidroid-core/src/agent.rs core/pidroid-core/src/ui/app.rs core/pidroid-core/src/jni/debug.rs core/pidroid-core/tests/conversation_tree.rs core/pidroid-core/tests/conversations.rs core/pidroid-core/Cargo.toml`, plus `runtime-js/dist` files, `&& git commit -m "feat(runtime): forkNode forks once per request id, records the branch at the entry's writer and submits idempotently"` (footer).

---

### Task 5: Report entries in the feed; the child and report debug ops (F4 entry kind, D5, D6, P13)

**Files:**
- Modify:
  - `RJ/ui-feed.ts`: `shapeEntry` for `pidroid.report`, `REPORT_KIND`;
  - `RJ/harness-adapter.ts`: `debugCreateTaskOwned(title?)` labels the child; the new `debugPostReport`;
  - `RJ/entry.ts`;
  - `CORE/src/ui/conversation.rs`: `FeedEntry::Report`, its cap;
  - the item assembly;
  - `CORE/src/ui/api/types.rs`: `UiItemKind::Report`, `UiReport`, `UiItem.report`;
  - `CORE/src/jni/debug.rs`: the `childNode` and `postReport` ops;
  - frb files.
- Test: `runtime-js/test/ui-feed.test.mjs`, `CORE/src/ui/conversation.rs` `mod tests`, `CORE/tests/conversation_tree.rs`.

**Interfaces:**
- **Consumes:** Task 1's `labelNode`; Task 2's `UiNodeKind`.
- **Produces:**
  - `ui-feed.ts`:
    - `export const REPORT_KIND = "pidroid.report"`;
    - `FeedEntry` gains `{ id; role: "report"; text; from?: string; kind: NodeKind; status: "answered" | "unanswered"; reason?: string; title: string; truncatedBytes? }`, made from a `pidroid.report` entry whose model message is a user message;
    - a wrong-typed `data` field is dropped: the kind defaults to `child`, the status to `unanswered`, the title to `DEFAULT_TITLE`.
  - `debugPostReport(parentId: string, fromId: string, status: string, text: string): Promise<void>`: `submit({type: "input", content: text, whenBusy: "followUp", requestId: "report:debug-" + fromId, entry: {kind: REPORT_KIND, data: {from, kind, status, title}}})`, with `kind` and `title` read from the child's `NodeDoc`.
  - `debugCreateTaskOwned(title?: string)`, which also `labelNode`s `{kind: "child", title}` in the same commit.
  - Rust:
    - `FeedEntry::Report { id, text, from: Option<String>, kind: String, status: String, reason: Option<String>, title: String, truncated_bytes }`;
    - `cap`: `from` kept only if `visible_conversation_id`; `kind` must parse, else `Child`; `status` `answered` or else `unanswered`; `reason` cleaned and cut at 64 characters; `title` through `clean_title`; `text` to `MAX_UI_TEXT`.
    - `UiItemKind::Report`; `pub struct UiReport { pub from_id: Option<String>, pub title: String, pub kind: UiNodeKind, pub answered: bool, pub reason: Option<String> }`; `UiItem.report: Option<UiReport>`.
  - jni debug ops: `childNode {title}` → `{conversationId}`; `postReport {parent, from, status, text}`.

- [ ] **Step 1: Write the failing tests.**
  - `ui-feed.test.mjs`:
    - `report_entry_shape`: a `pidroid.report` entry gives `role: "report"` with its fields and the user text;
    - `report_bad_data`: `data: 5` gives the defaults.
  - `conversation.rs` tests:
    - `report_bad_from_dropped` (Review Focus 5): `from` of `1`, `0`, `x` or 40 digits → `None`, and the push still parses;
    - `report_caps`: a 100-character reason is cut to 64; a U+202E title is cleaned.
  - `conversation_tree.rs` `report_card_item`:
    - a parked write call; `childNode {title:"J child"}`; the card is denied;
    - `postReport` to FIRST;
    - FIRST's `watch_conversation` holds one `Report` item with `from_id == child`, `title == "J child"` and `answered`, then the model's answer.
    - The model's request body holds the report text as a user message (the `ScriptedServer` log).
- [ ] **Step 2: Run and confirm they fail.** `cd runtime-js && node --test test/ui-feed.test.mjs && npm run build && cd ../core && cargo nextest run -p pidroid-core --lib ui::conversation && cargo nextest run -p pidroid-core --features test-hooks --test conversation_tree`. Expected: FAIL.
- [ ] **Step 3: Implement,** then regenerate frb. The UI renders `Report` items in Task 8; until then the conversation page treats them as user items (one `case` in `conversation_page.dart`, removed in Task 8).
- [ ] **Step 4: Run** the Step 2 commands and `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit** `git add runtime-js/src/ui-feed.ts runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts runtime-js/test/ui-feed.test.mjs core/pidroid-core/src/ui/conversation.rs core/pidroid-core/src/ui/api/types.rs core/pidroid-core/src/jni/debug.rs core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/conversation_tree.rs ui/lib/conversation/conversation_page.dart`, plus the assembly file and the regenerated files, `&& git commit -m "feat(ui-api): reports from child runs are pidroid.report entries shown as their own item"` (footer).

---

### Task 6: `entryText`, the full text of one entry (P14)

**Files:**
- Modify: `RJ/conversation-tree.ts`, `RJ/harness-adapter.ts`, `RJ/entry.ts`, `CORE/src/agent.rs` (`Agent::entry_text`), `CORE/src/ui/app.rs` (`App::entry_text`, `MAX_ENTRY_TEXT`), `CORE/src/ui/api/mod.rs` (frb `entry_text`), frb files.
- Test: `CORE/tests/conversation_tree.rs`.

**Interfaces:**
- **Consumes:** `joinText` from `ui-feed.ts` (with `images: false`); Task 5's `REPORT_KIND`.
- **Produces:**
  - `entryText(conversationId: string, entryId: string): Promise<{ text: string }>`:
    - it finds the entry with `conversation.entries({minEntryId: id, maxEntryId: id}, 1, …)`, so inherited entries of a fork count;
    - user, user-input and report entries give their user text, and an assistant entry its text blocks; anything else is `invalid: not a message`;
    - nothing is cut.
  - `pub const MAX_ENTRY_TEXT: usize = 8 * 1024 * 1024`; `App::entry_text(&self, conversation_id: &str, entry_id: &str) -> Result<String, AppError>`, which validates both ids and refuses past the cap with `LimitExceeded: the message is <n> bytes; at most 8388608`;
  - frb `pub async fn entry_text(conversation_id: String, entry_id: String) -> Result<String, UiError>`.
- [ ] **Step 1: Write the failing tests** in `conversation_tree.rs`:
  - `entry_text_full`: an answer of 300 KiB (a fixture built in the test with `script()` over a long text delta) gives exactly the 300 KiB text, while the feed item is cut at 256 KiB.
  - `entry_text_inherited`: a fork's `entry_text` of the parent's user entry equals the parent's.
  - `entry_text_refusals`: a tool-result entry → `invalid`; an unknown entry → `NotFound`; a malformed id → `Invalid` without calling the agent.
- [ ] **Step 2: Run and confirm they fail.** `cd runtime-js && npm run build && cd ../core && cargo nextest run -p pidroid-core --features test-hooks --test conversation_tree`. Expected: FAIL.
- [ ] **Step 3: Implement,** then regenerate frb.
- [ ] **Step 4: Run** the Step 2 command and `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit** `git add runtime-js/src/conversation-tree.ts runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts core/pidroid-core/src/agent.rs core/pidroid-core/src/ui/app.rs core/pidroid-core/src/ui/api/mod.rs core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/conversation_tree.rs`, plus the regenerated files, `&& git commit -m "feat(ui-api): entry_text reads one message's whole text for Copy"` (footer).

---

### Task 7: The date and time zone in the system prompt (P15, P18)

**Files:**
- Create: `RJ/builtins/clock/index.ts`, `RJ/builtins/clock/package.json`, `runtime-js/test/clock.test.mjs`.
- Modify:
  - `CORE/src/broker/clock.rs`: `Today`, `today`, `system_zone_name`;
  - `CORE/src/agent.rs`: host function `clock_today`;
  - `CORE/src/jni/debug.rs`: the `clockToday` op;
  - `RJ/harness-adapter.ts`: `installBuiltin(registry, "clock", clockPkg, Clock)` right after `user-instructions`;
  - the rebuilt `runtime-js/dist/builtins.json` and bundle.
- Test: `CORE/src/broker/clock.rs` `mod tests`, `CORE/tests/conversation_tree.rs`.

**Interfaces:**
- **Consumes:** `Clock::{now_ms, local_offset_secs}`, `settings.clock` (`agent.rs`), `json_host_fn`, and `section` and `defineExtension` from Pi Durable.
- **Produces:**
  - `pub struct Today { pub date: String, pub weekday: &'static str, pub offset: String, pub zone: Option<String> }`:
    - `date` is `YYYY-MM-DD`;
    - `weekday` is the English name;
    - `offset` is `+HH:MM` or `-HH:MM`.
  - `pub fn today(now_ms: u64, offset_secs: i32, zone: Option<&str>) -> Today`, pure, with `time`. A zone failing the Values regex becomes `None`.
  - `pub fn system_zone_name() -> Option<String>`:
    - Android: `persist.sys.timezone` through `libc::__system_property_get` (declare it `extern "C"` as `tzset` is, if `libc` 0.2.191 does not bind it);
    - elsewhere: `TZ` when it matches, else the `/etc/localtime` link target after `zoneinfo/`.
  - The host function `clock_today` `{}` → `{"date","weekday","offset","zone"?}`, from `settings.clock`. It has no arguments and no data out (P18).
  - JS: `export function clockSection(t: { date: string; weekday: string; offset: string; zone?: string }): string`, the Copy text; and `Clock = defineExtension({name: "clock", sections: [section("clock", render)]})`. A host error renders nothing, as `user-instructions` does.
  - jni debug op `clockToday` → the host function's value (for Task 9).
- [ ] **Step 1: Write the failing tests.**
  - `clock.rs` tests:
    - `today_uses_local_midnight` (Review Focus 4): `2026-12-07T23:30Z` with `+14:00` gives `2026-12-08` `Tuesday`; with `-12:00`, `2026-12-07` `Monday`; with `0`, `2026-12-07`;
    - `offset_text`: `-12600` → `-03:30`;
    - `zone_name_absent`: `Some("Europe/Berlin")` is kept; `Some("../etc")` and `Some("")` give `None`.
  - `clock.test.mjs`: `section_text` with and without `zone`, as in Copy exactly.
  - `conversation_tree.rs` `clock_section_in_request`: with a `ManualClock` at a fixed instant and offset, the first model request's system text contains `<clock>` and `Today's date on the user's phone: `, with the date the clock gives.
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --lib broker::clock && cd ../runtime-js && node --test test/clock.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement,** then `npm run build`.
- [ ] **Step 4: Run** the Step 2 commands, `cargo nextest run -p pidroid-core --features test-hooks --test conversation_tree --test ext_loader --test adversarial_boundary`, and `cd runtime-js && npm test`. Expected: PASS, `decoders_never_panic` included.
- [ ] **Step 5: Commit** `git add core/pidroid-core/src/broker/clock.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/jni/debug.rs core/pidroid-core/tests/conversation_tree.rs runtime-js/src/builtins/clock/index.ts runtime-js/src/builtins/clock/package.json runtime-js/src/harness-adapter.ts runtime-js/test/clock.test.mjs`, plus the `runtime-js/dist` files, `&& git commit -m "feat(runtime): a daily clock section gives the agent today's date and the phone's time zone"` (footer).

---

### Task 8: The Flutter UI: list rows, the crumb, read-only pages and the report card (F2, P6, P8, P9, P13)

**Files:**
- Create: `ui/lib/conversation/node_crumb.dart`, `ui/lib/conversation/report_card.dart`.
- Modify: `ui/lib/shell.dart` (`_title`, the read-only composer), `ui/lib/shell_drawer.dart`, `ui/lib/conversation/conversation_list_page.dart`, `ui/lib/conversation/conversation_page.dart` (the crumb above the items, `Report` items), `ui/lib/composer.dart` (`readOnlyNote`).
- Test: `ui/test/{conversation_test.dart,conversation_list_test.dart,shell_test.dart,composer_test.dart}`, `ui/test/fake_gateway.dart`, `ui/test/chat_fixtures.dart`.

**Interfaces:**
- **Consumes:** Task 2's `UiConversationMeta.{kind, forkedFrom, openId}`; Task 3's `UiConversation.node`; Task 5's `UiItem.report`; `Gateway.openConversation`.
- **Produces:**
  - `NodeCrumb({required UiNode node, required ValueChanged<String> onOpen})`. It shows the Copy crumb for `node.up` and nothing when `up` is null. It is a `TextButton` with the title as untrusted plain text (`ConversationTitle`).
  - `ReportCard({required UiItem item, required ValueChanged<String> onOpen})`: the Copy heading, the status line, the text as plain selectable text (not Markdown, like a user bubble), and `Open` only when `fromId` is set.
  - `Composer.readOnlyNote: String?`: when set, the text field, attach and send are replaced by the note.
  - Shell:
    - `_title()` uses `conv.node.title` when non-empty, else the list title, else `Untitled`;
    - the drawer and list page show the fork subtitle and open `openId`;
    - a row is selected when `id` or `openId` is shown.
- [ ] **Step 1: Write the failing widget tests.**
  - `conversation_test.dart`:
    - `fork_crumb_opens_parent`: tapping `Forked from Plan ›` calls `openConversation("2")`;
    - `child_read_only_note`: `read_only: true` shows the note with the up title, with no text field;
    - `report_card_open`: `Report from J child`, `Answered`, and `Open` → `openConversation(child)`;
    - `report_card_no_from`: no `Open`.
  - `conversation_list_test.dart`:
    - `fork_subtitle`: `Forked from Plan · …`;
    - `tap_opens_current`: a row with `openId` `"7"` opens `"7"`.
  - `shell_test.dart`: `title_from_node`: a shown child not in the list shows its node title.
  - `composer_test.dart`: `read_only_hides_input`.
- [ ] **Step 2: Run and confirm they fail.** With the export: `cd ui && flutter test test/conversation_test.dart test/conversation_list_test.dart test/shell_test.dart test/composer_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement.** Remove Task 5's temporary `case`.
- [ ] **Step 4: Run** the whole `flutter test` and `flutter analyze`. Expected: PASS, no issues.
- [ ] **Step 5: Commit** `git add ui/lib/shell.dart ui/lib/shell_drawer.dart ui/lib/composer.dart ui/lib/conversation/conversation_list_page.dart ui/lib/conversation/conversation_page.dart ui/lib/conversation/node_crumb.dart ui/lib/conversation/report_card.dart ui/test/conversation_test.dart ui/test/conversation_list_test.dart ui/test/shell_test.dart ui/test/composer_test.dart ui/test/fake_gateway.dart ui/test/chat_fixtures.dart && git commit -m "feat(ui): forked rows, the parent crumb, read-only child pages and report cards"` (footer).

---

### Task 9: Emulator self-tests: a real kill mid fork-then-submit, and the clock against Kotlin (P15, P17)

**Files:**
- Modify: `ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt`.

**Interfaces:**
- **Consumes:** Task 4's `forkNode` and `treeProbe` ops; Task 7's `clockToday` op; the suite's `writePending`, `continuations`, `ensureConversation`, `turn` and `storeTestKey`.
- **Produces:** in the `lifecycle` suite:
  - `clock_today_matches_kotlin`, after `clock_matches_platform`;
  - `tree_kill_mid_fork`, after `codemode_kill_replay` and before `kill_resume_via_alarm`, with the continuation `treeKillMidForkContinued` in `continuations`.
- [ ] **Step 1: Write the self-tests.**
  - `clock_today_matches_kotlin`:
    - `date` equals `LocalDate.now().toString()`;
    - `weekday` equals `LocalDate.now().dayOfWeek` in English title case;
    - `zone` equals `ZoneId.systemDefault().id`.
    - If `zone` is absent, the test fails with `system_zone_name found nothing; persist.sys.timezone is <value>`.
    - It retries once across midnight (the date read before and after must agree).
    - It logs `PidroidTest clock_today <date> <zone>`.
  - `tree_kill_mid_fork`:
    - `storeTestKey`, `turn("hello")`;
    - `forkNode {at:"newestUser", kind:"alt", requestId:"act_00000000000000f9", submit:"continue", stopAfterFork:true}` gives `submitted: false`;
    - `writePending` with the parent id, the user entry id and the alt's id;
    - `Process.killProcess`.
  - `treeKillMidForkContinued`:
    - the same `forkNode` without `stopAfterFork` gives the same id, `created: false`, `submitted: true`;
    - then wait until `treeProbe` gives `nodes 1`, `submitted true`, `ownEntries 1` (at most 30 s).
- [ ] **Step 2: Build** with the export: `cd ui/android && ./gradlew -Ppidroid.abis=x86_64 :app:compileDebugKotlin`. Expected: compiled.
- [ ] **Step 3: Run** `scripts/emulator-selftest.sh lifecycle`. Expected: `failed=0` with both new tests among the passes.
  - If `clock_today_matches_kotlin` fails on the zone, `system_zone_name` is fixed in Task 7's code with its own unit test. Re-run.
  - Record which source gave the zone, for the rulings file.
- [ ] **Step 4: Commit** `git add ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt` (and any fix) `&& git commit -m "test(android): a fork-then-submit survives a real kill; the clock section matches Android's date and zone"` (footer).

---

### Task 10: Journeys J52 and J53 (P16)

**Files:**
- Modify: `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:**
  - the journey helpers `startApp`, `openNewConversation`, `send`, `waitAnswer`, `cardWith`, `tap`, `waitFor`, and the drawer helpers;
  - `_debug.invokeMethod('debugCall', …)` with Task 4's `forkNode` and Task 5's `childNode` and `postReport`;
  - Phase 4's `Arming.delay`.
- **Produces:**
  - **J52 `tree_fork_breadcrumb`**, registered after J51.
    - **Preconditions:** a model is set up (the in-app mock).
    - **Steps:**
      1. a new conversation; send `J52 plan`; wait for the answer;
      2. `forkNode {at:"newest", kind:"fork", requestId:"act_00000000000000b2"}`;
      3. open the drawer; tap the new row;
      4. tap the crumb.
    - **Expected:**
      - the drawer has two `J52 plan` rows, one with the subtitle `Forked from J52 plan · …`;
      - the fork shows the parent's transcript and the crumb `Forked from J52 plan ›`;
      - the crumb opens the original, which has no crumb.
  - **J53 `tree_child_report_open`**, right after J52.
    - **Preconditions:** the mock's `pidroid-call:` turns.
    - **Steps:**
      1. a new conversation: `pidroid-call:write {"path":"/workspace/j53.txt","content":"x"}`, which parks on its card;
      2. `childNode {title:"J53 child"}`;
      3. `Deny` on the card (after `Arming.delay`); wait for the answer;
      4. `postReport {parent, from, status:"answered", text:"J53 report"}`; wait for the answer to it;
      5. tap `Open` on the report card; tap the crumb.
    - **Expected:**
      - the card `Report from J53 child`, `Answered`, `J53 report`;
      - the child page titled `J53 child` with the crumb `Child of pidroid-call:write …›` (the parent's title) and a composer (the owner call has ended);
      - the crumb opens the parent, where the report card is still shown.
  - `user-journeys.md`:
    - both entries with Preconditions, Steps, Expected and Crosses: UI → frb (`open_conversation`, the list and feed streams) → core (list and feed caps, `fork_node`) → JS (`forkNode`, `conversationCreated`, `nodeHeader`, the report shape) → Durable (`forkConversation`, task ownership);
    - Coverage rows;
    - the count line: 44.
- [ ] **Step 1: Write** J52, J53 and their `user-journeys.md` entries.
- [ ] **Step 2: Check they build.** With the export: `cd ui/android && ./gradlew :app:buildRustDebug`; `cd ui && flutter analyze && flutter build apk --debug -t integration_test/app_test.dart --target-platform android-x64`. Then `grep -c "pidroidTest('tree_fork_breadcrumb'\|pidroidTest('tree_child_report_open'" ui/integration_test/app_test.dart` gives 2. They first run on the emulator in Task 11.
- [ ] **Step 3: Commit** `git add ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "test(android): journeys J52 and J53, a forked conversation's crumb and a child opened from its report"` (footer).

*The final whole-branch review and its fix wave run here, before Task 11.*

---

### Task 11: The phase-end full run, the records and the architecture spec

**Files:**
- Create: `docs/superpowers/plans/2026-12-07-pidroid-v2-phase7-0-conversation-tree-rulings.md`.
- Modify: `docs/testing/user-journeys.md` ("Last runs"), this plan (Entry record), `SPEC`.

- [ ] **Step 1: Run the suites.** With the export and the Rust variables: `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud API 36, the runcloud CLI per `CLAUDE.md`). Expected:
  - `test.sh` passes with the Flutter and Android steps run;
  - `ui` `failed=0` of 44, with J49–J51, J52 (`tree_fork_breadcrumb`) and J53 (`tree_child_report_open`) among the passes;
  - every `all` suite OK, `lifecycle` with `tree_kill_mid_fork` and `clock_today_matches_kotlin` included.

  A failure is fixed in the task that owns the code, as its own `fix(...)` commit, and the run is repeated. A flake that passes unchanged on re-run is recorded as one.
- [ ] **Step 2: Record `bootMs`.** Run `scripts/emulator-selftest.sh perf` and take the medians of 5 cold starts. Compare them with Phase 6's; the two new documents are written per creation, not at boot. This is a record, not a gate.
- [ ] **Step 3: Edit the architecture spec:**
  - §7.4 (L430–L463): `pidroid.tree` and `pidroid.node` replace the conversation list document; old data is refused;
  - §7.2's built-in list (L543): `conversation-meta` keeps the tree's labels and branch index, and `clock` (a date-granular section) is added;
  - §7.6: any node opens, with an `up` crumb, and child pages are read-only while their task lives;
  - §10: "7-0 adds the host call `clock_today`, which has no class A exit (P18); class E `tree_push_caps`".
- [ ] **Step 4: Record.** Write the counts, durations, date and commit in `user-journeys.md` "Last runs" and in this plan's Entry record. The rulings file holds:
  - D1–D6 and P1–P22, each with any change made during the phase;
  - Task 9's zone source;
  - the design defects below;
  - the upstream state on the day: npm latest, upstream `main`, PR #12562;
  - the `bootMs` medians.
- [ ] **Step 5: Commit** `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase7-0-conversation-tree.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase7-0-conversation-tree-rulings.md docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "test(android): phase 7-0 full run; architecture spec follows plan 7-0"` (footer).

---

## Entry record

- Task 9 emulator run (`lifecycle` suite): *to be filled.*
- Phase end (Task 11): *to be filled.*

## Known gaps after Phase 7-0

- **No Stop on a child page or for the parent's children** (P8). It comes with Phase 7.
- **Raw forks by extensions are not in the branch index** (P1).
- **A read-only page can lag its owner task's end** until the next push or reopen (P8).
- **A child's failed run adds no notice** (P20).
- **The prompt has the date, not the time of day** (P15). Template variables in instructions are deferred.
- **Nothing scrolls to the owning entry** when a crumb is tapped (P9). That is Phase 8's.

## Self-review

- **Spec coverage:**

  | Design item (7-0 row and F1–F3, F8) | Task |
  |---|---|
  | `pidroid.tree` and `pidroid.node` replace `pidroid.conversations`; old data refused | 1, 2 |
  | `conversationCreated` writes both; the branch index | 1, 4 (P1) |
  | `conversationFor` opens any node | 2 |
  | Breadcrumb and the read-only child page | 3, 8 |
  | `act_` request ids and the fork-then-submit helper with dedupe | 4 |
  | `pidroid.report` entry kind in the feed | 5, 8 |
  | `entryText` for Copy | 6 |
  | Debug hooks for fork, alt and task-owned children | 4, 5 |
  | Exit test: nodes open with breadcrumbs; a kill mid fork-then-submit leaves one node and one submission | 4, 9, 10 |
  | F8 Hide fields, no purge | 1 (P7) |
  | §7.4 spec edit | 11 |
  | The agent's date (task brief) | 7, 9 |

- **Type consistency:**
  - `NodeKind`, `TreeRow`, `NodeState`, `Branch`, `TreeDoc`, `NodeDoc`, `labelNode`, `recordBranch`, `findBranch`, `setCurrent`, `titleOf`, `listItems` (1) → 2, 3, 4, 5.
  - `readOnly`, `UiNodeKind`, `UiConversationMeta.{kind, forked_from, open_id}` (2) → 3, 8.
  - `FeedNode`, `FeedCrumb`, `nodeHeader`, `UiNode`, `UiCrumb` (3) → 8.
  - `forkNode`, `ForkSubmit`, `debugStopAfterFork`, `debugTreeProbe`, `App::fork_node`, `valid_action_id`, `action_id`, the `forkNode` and `treeProbe` ops (4) → 9, 10.
  - `REPORT_KIND`, `FeedEntry::Report`, `UiReport`, `UiItem.report`, the `childNode` and `postReport` ops (5) → 6, 8, 10.
  - `entryText`, `App::entry_text`, frb `entry_text` (6).
  - `Today`, `today`, `system_zone_name`, `clock_today`, `clockSection`, the `clockToday` op (7) → 9.
- **Review Focus:** 1 → Task 4; 2 → Task 1; 3 → Task 2; 4 → Task 7; 5 → Task 5.
- **Proportion:** the plan holds decisions, signatures, values, copy and test names; no bodies.
- **Design defects found while planning:**
  1. **The hook cannot find an entry's writer.** `conversationCreated` may not read tables (`PDH` L744). So F1's "the branch is recorded on the `pidroid.node` of `entry(at).conversationId`" cannot run in the hook, and R8's mitigation ("written atomically by the hook") does not hold. `forkNode` records branches instead (P1).
  2. **`conversation.fork()` cannot dedupe.** F3's "looks for it first in the same commit" needs a read before the fork's table write. The convenience's `init` runs after it, with table reads refused (`PDH` L570–L572). The upstream raw-commit pattern (`EX/43` L67–L73) is used (P2).
  3. **`thread` is listed on `pidroid.tree` rows that `alt` nodes never have,** and F2's `current` is missing from F1's field list (P6).
  4. **"Stop only" on child pages assumes a per-conversation Stop that PiDroid does not have**; only `debugAbort` and the app-wide stop exist (P8).
  5. **A fork's title is unspecified;** a fresh fork would read `New conversation` (P3).
  6. **The report card needs the child's title,** which `{from, kind, status}` lacks; feed shaping is synchronous. Also, F2's "Feed: unchanged in kind" does not hold once reports render (P13).
  7. **Phase 9's `jiff` tzdata claim is unverified on API 36:** `jiff` 1.1.0 does not look in the tzdata APEX (`enabled.rs` L30–L41). The fallback is `TimeZoneDatabase::from_concatenated_path` (`db/mod.rs` L397). 7-0 avoids `jiff` (P15).
  8. **`run_failed` checks the conversation list,** so a failed child run is silently dropped (P20; Phase 7).
  9. **Small citation slips:** `inspect` is `PDH` L944, not L942; the design's upstream `main` is now two commits behind (e7138f1), with no durable API change.
