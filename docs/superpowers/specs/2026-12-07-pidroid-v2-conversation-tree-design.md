# PiDroid v2 Phases 7–9: Conversation tree, subagents, per-message actions and scheduling (shared design)

- **Date:** 2026-12-07. Written without owner review (`CLAUDE.md`, "Autonomy between phases"). Every open question
  has a recommended ruling in [Open questions](#open-questions); the controller confirms or changes them before the
  first plan.
- **Owner input:** [v2 list](../decisions/v2-list.md) rows 7–9 and the paragraph under the table ("Phases 7–9 share one
  design, made before Phase 7"); [post-v1 backlog](../decisions/post-v1-backlog.md) "Per-message actions", "Scheduling
  tool", "Agent roles" and "Delete conversation". The owner's hypothesis: "phases 7, 8, and 9 will have some overlap in
  how they're implemented since they all involve variations of forking conversations and maintaining conversation
  trees and how that interacts with the primitives provided by Pi Durable."
- **Spec:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) §7.1 (lifecycle, L247–270), §7.3
  (boundary, grants and approvals, L308–428), §12 "Later" (L857–873), Appendix B row "fork/clone" (L1024). This design
  does not edit the architecture spec; [Architecture spec updates](#architecture-spec-updates) lists the edits.
- **Research input:** [upstream research for phases 5–9](../decisions/2026-12-07-upstream-research-phases-5-9.md)
  section B. Every claim used here was re-checked in the pinned sources; corrections are in
  [Upstream baseline](#upstream-baseline-verified).
- **Upstream checked 2026-12-07:** `@earendil-works/pi-durable` latest on npm is **1.8.0** (`npm view`, modified
  2026-12-03), the version `runtime-js/package.json` pins. Upstream `main` @ 7bfd08b has only code-mode changes in
  `[Unreleased]` (`packages/durable/CHANGELOG.md` L3–L17) and no conversation deletion (`deleteConversations` is not in
  `packages/durable/src`). For time zones, `jiff` **1.1.0** (crates.io, 2026-12-02, about 338 M downloads).
- **Abbreviations:**
  - `PD` = `runtime-js/node_modules/@earendil-works/pi-durable` (installed 1.8.0);
  - `PDT` = `PD/dist/types.d.ts`; `PDH` = `PD/dist/harness/types.d.ts`; `README` = `PD/README.md`;
  - `EX` = `packages/durable/test/examples/` of the upstream clone (`/home/user/ext/pi` @ 7bfd08b). The examples are
    not in the npm package; the ones cited use only 1.8.0 APIs, except where noted;
  - `PCA` = `packages/coding-agent/` of the same clone (prior art only; not a PiDroid dependency);
  - `RJ` = `runtime-js/src`; `CORE` = `core/pidroid-core/src`.

## Contents

- [Intent](#intent)
- [Goals](#goals), [Non-goals](#non-goals), [Anti-goals](#anti-goals)
- [Upstream baseline (verified)](#upstream-baseline-verified)
- [How PiDroid works today](#how-pidroid-works-today)
- [The shared foundation](#the-shared-foundation)
  - [F1. The tree model](#f1-the-tree-model)
  - [F2. How the UI shows branches and child runs](#f2-how-the-ui-shows-branches-and-child-runs)
  - [F3. Idempotent request ids](#f3-idempotent-request-ids)
  - [F4. The return path from a child to its parent](#f4-the-return-path-from-a-child-to-its-parent)
  - [F5. Capabilities and approvals for child runs; agent roles](#f5-capabilities-and-approvals-for-child-runs-agent-roles)
  - [F6. Scheduled runs and the Waker](#f6-scheduled-runs-and-the-waker)
  - [F7. Recurrence](#f7-recurrence)
  - [F8. Deletion readiness](#f8-deletion-readiness)
- [Phase 7: subagents and agent roles](#phase-7-subagents-and-agent-roles)
- [Phase 8: per-message actions](#phase-8-per-message-actions)
- [Phase 9: scheduling](#phase-9-scheduling)
  - [Phase 9 early slice (PR #146)](#phase-9-early-slice-pr-146)
- [Phase split](#phase-split)
- [Risks](#risks)
- [Open questions](#open-questions)
- [Architecture spec updates](#architecture-spec-updates)
- [Left to the planners](#left-to-the-planners)

## Intent

Three features on the owner's list are one mechanism seen from three sides:

- **Subagents** (Phase 7): the main agent hands a task to a child conversation, usually under a narrower **agent
  role**, and gets the answer back.
- **Per-message actions** (Phase 8): fork a new conversation from a message, retry a reply, copy a message.
- **Scheduling** (Phase 9): the agent arranges for work to run later or repeatedly, and the phone wakes to do it.

In Pi Durable each of these is a conversation that is made from, or owned by, another one. Durable already stores
both kinds of edge (`ConversationRecord.parent` and `.owner`, `PDT` L420–432), already makes the children
(`fork`, `createConversation` with task ownership), and already runs sleeps, signals and wakes that survive process
death. PiDroid builds one **conversation tree** layer over those primitives once, and each phase adds a thin feature
on top. This design fixes that layer, the security rules for runs nobody is watching, and the phase order.

## Goals

1. **One tree, read from Durable.** Every conversation PiDroid shows is a node; branches (`parent`) and child runs
   (`owner`) are edges Durable already stores. PiDroid keeps only what Durable cannot answer (titles, kinds, roles,
   the branch index), written in the same commits as the edges.
2. **Every node can be opened.** Today only listed top-level conversations open (`RJ/harness-adapter.ts` L554–568);
   after the foundation any node opens in the same conversation page, with a breadcrumb back to its parent.
3. **Exactly-once effects across crashes.** Every PiDroid action that makes a node or submits to one is idempotent by a
   request id with a fixed grammar ([F3](#f3-idempotent-request-ids)).
4. **One return path.** Answers come back to the parent through Durable's `notify`/`SubmissionSettled` (foreground)
   or a reporter task that posts a marked input (background, scheduled), never through custom polling.
5. **A child never holds more than its parent.** Roles narrow tools (enforced by Durable against the model) and
   capabilities (enforced by Rust as a filter), and never widen either.
6. **Scheduled runs use the existing wake chain** (Durable sleep → `onWake` → `waker.rs` → `Waker.kt` exact alarm),
   with two small fixes for the awake cap and for notifications.
7. **The tree lines up with upstream deletion** (earendil-works/pi PR #12562) so adopting it later changes no format.

## Non-goals

- **Deleting messages or conversations.** It waits for upstream (`post-v1-backlog.md` "Delete conversation"). Until
  then PiDroid can only hide a node ([F8](#f8-deletion-readiness)).
- **In-place branch navigation inside one transcript** (Pi coding agent's `/tree`, `PCA/docs/sessions.md` L36–L48).
  Durable's model is "a fork is a new conversation" (`README` L876–L883); PiDroid shows alternatives by switching
  conversations ([F2](#f2-how-the-ui-shows-branches-and-child-runs)).
- **Branch summaries** (`/tree` carrying the abandoned path into the new branch, `PCA/docs/sessions.md` L48).
- **Nested subagents** (a subagent starting its own) in Phase 7 ([OQ-6](#open-questions)).
- **Messaging a running foreground subagent** from the UI ([OQ-9](#open-questions)).
- **Calendar-driven schedules and phone alarms as a device provider.** Phase 6's calendar is read-only; a future
  device provider can feed the same schedule task.
- **Per-extension permissions** (architecture §12, OD-14): roles narrow per conversation, not per extension.
- **A separate background spend budget** (architecture §12, L867) unless Phase 9 use shows a need
  ([Risks](#risks) R7).

## Anti-goals

- **A tree store of our own beside Durable's.** The edges live in Durable; PiDroid's documents only index and label
  them, and are written in the creating commit (`HarnessOptions.conversationCreated`, `PDH` L742–L746).
- **Custom SQL to purge conversations** (research B4, `CLAUDE.md` data policy). Use upstream deletion when released.
- **A cron daemon or a second alarm.** One exact alarm stays the only wake (architecture §7.1 L255–L262).
- **Widening through a child.** No role, schedule or subagent path may reach a tool or capability its creator could
  not.
- **Scheduled work the user cannot see or cancel.** Every schedule is approved on a Rust card, listed, and
  cancellable from the app.
- **Migration code** (`CLAUDE.md`). The conversation list document is replaced by a new kind and older data is
  refused with "delete the data directory" ([F1](#f1-the-tree-model)).

## Upstream baseline (verified)

Each claim of research section B, checked in the installed 1.8.0 sources and the cited examples.

| Claim | Verified at | Status |
|---|---|---|
| `ConversationRecord = {id, parent?: {conversationId, at}, owner?: {conversationId, taskId}}` | `PDT` L420–L432 | Holds. `parent.at` is inclusive; `owner` is "used for attribution, subtree abort, and subtree idle waits" (L429). |
| Ownership is `ownerless` or `{kind: "task", taskId}` | `PDT` L413–L418 | Holds. |
| `conversation.fork(at, options)`; a fork sees the parent through `at`, keeps the parent's agent **as of `at`**, gets a fresh provider session | `PDH` L898; `README` L883, L506 | Holds. `options.agent` overrides in the creating commit (`PDH` L575–L580). |
| `tx.forkConversation`, `tx.createConversation`, `tx.scanConversations` in a commit | `PDT` L947, L961–L968; `EX/02-forks.ts` L35–L38 | Holds. |
| `scanConversations` can find children | `PDT` L790–L795 | **Partly.** `ConversationQuery` has `ownerConversationId` and `ownerTaskId` only: there is **no index by `parent`**, so the forks of a conversation cannot be listed from Durable. PR #12562 adds a `parentConversationId` index (research B4), unreleased. PiDroid keeps its own branch index ([F1](#f1-the-tree-model)). |
| `conversation.context(ctx, {at})` and fork-aware `entries()` | `PDH` L889–L897 | Holds. `EntryRecord.conversationId` names the conversation that wrote an entry (`PDT` L446–L448), which the branch index uses. |
| A task-owned child starts as a copy of its owner conversation's agent | `README` L506 | Holds. |
| `submit({requestId})` is idempotent: a retried request id returns the existing submission | `README` L129–L136; `PDH` L33; `PDT` L959 `submissionByRequest` | Holds, **per conversation** ("conversation-scoped request ID"). |
| `submit({notify: {taskId, key}})` delivers `SubmissionSettled` in the settling commit; a tool parks on it | `PDH` L35–L39; `PDT` L496–L499; `README` L432; `EX/43-subagent-waits.ts` L52–L86 | Holds. |
| A task can admit a submission in the same commit as its own state change | `PDH` L120–L126 (`ConversationHandle`), L876 (`admit`); `EX/34-submit-in-commit.ts` L64–L85 | Holds. Admission must come before the commit's first table write (`PDH` L870–L874). |
| A placed input can carry its own entry kind and data | `PDH` L23–L28 (`InputEntry`), L58 | Holds. **Not in the research:** this is the upstream way to mark a report from a child, instead of example 22's text prefix. |
| Background boundary: a conversation-owned task with `background: true` survives the parent's abort and idle waits | `PDT` L403–L404; `README` L925 | Holds. Only conversation-owned tasks can be background. |
| `EX/22-subagent-background.ts`: anchor task, reporter task, request ids | `EX/22` L62–L72 (anchor), L80–L127 (reporter), L91 and L117 (request ids), L184–L204 (spawn) | Holds. |
| `EX/21-subagent-foreground.ts` | `EX/21` L56–L94 | Holds, but L17 and L63–L66 use `discoveryCatalog`, which is **unreleased** (durable CHANGELOG `[Unreleased]`). PiDroid must not depend on it. |
| `sleepUntil(until, checkpoint)`; no sleep mid-phase | `PDT` L321–L327; `README` L140–L162 | Holds. |
| No cron or recurrence primitive | grep of `PD/dist/**/*.d.ts` for `cron`/`recur` finds only `recursive` fs options | Holds. |
| Signals: one wait per key, early signals kept; `harness.signal` results | `README` L214–L262 (L257–L258) | Holds. |
| Host wake: `onWake(wake)`, `wake()`, `resume()` | `PDH` L760–L769, L787–L796, L925–L932; `README` L166–L212 | Holds. Sleep deadlines use `HarnessOptions.now` (`PDH` L748–L751). |
| Child task trees, join policies, bottom-up abort | `README` L932–L957; `PDT` L361–L371 | Holds. |
| `watchTaskGraph` shows live tasks with their owned conversations | `PDH` L967; `PD/dist/harness/task-graph.d.ts` L32–L48; `README` L959–L974 | Holds, **live tasks only** (L974): once a schedule or subagent task ends, only `ConversationRecord.owner` links its children. |
| `AgentState.tools` decides what is enabled; `modelTools` "never widens"; code mode resolves among `callable` | `PDH` L483–L505; `README` L437–L453 | Holds. A role must restrict `tools`, not only `modelTools`, or code-mode scripts can still call a hidden tool. |
| `maxTurns` is inherited by task-owned children and forks | `PDH` L510–L515 | Holds. |
| No conversation deletion in 1.8.0 | grep of `PD/dist` and upstream `packages/durable/src` for `deleteConversation`: none | Holds. PR #12562 status is from the research (WebFetch, 2026-12-07); this session could not reach the GitHub API to re-check it. |

## How PiDroid works today

- **One Harness, many ownerless conversations.** Root (id 1) is hidden and never created (`RJ/harness-adapter.ts`
  L9–L15). New conversations come from `createConversation` (L576–L582).
- **The list is a session document,** `pidroid.conversations` v1 (`RJ/builtins/conversation-meta/index.ts` L40–L47),
  filled by `conversationCreated`, which **skips task-owned conversations** (L136–L140), capped at 500 rows by
  dropping the oldest unpinned (L31, L103–L120).
- **Only listed conversations open.** `conversationFor` refuses anything not in the list (`RJ/harness-adapter.ts`
  L554–L568). Rust's `open_conversation` asks the runtime to select it (`CORE/ui/app.rs` L524–L540); the feed follows
  one selected conversation (`RJ/ui-feed.ts` L1–L5).
- **Forks exist only as a test hook** (`debugFork`, `RJ/harness-adapter.ts` L1273–L1283), and a task-owned
  conversation as another (`debugCreateTaskOwned`, L1286–L1296).
- **"Retry" already means something:** `retryConversation` submits `{type: "continue"}` after a failed run
  (`RJ/harness-adapter.ts` L1018–L1042). Phase 8's per-message retry is a different action ([Phase 8](#phase-8-per-message-actions)).
- **Request ids** from the UI are `ui_` plus 16 random hex digits, minted per tap in Rust (`CORE/ui/app.rs` L941–L955).
- **Feed texts are capped** at 256 KiB (`RJ/ui-feed.ts` L25, `MAX_UI_TEXT`); entries are `User`, `Assistant` and
  `ToolResult` (`CORE/ui/conversation.rs` L83–L136). The Flutter page has no message actions
  (`ui/lib/conversation/conversation_page.dart`).
- **Wake chain:** `onWake` arms an in-process timer and reports to Rust (`RJ/harness-adapter.ts` L262–L279); the
  report is made inactive while every live task waits only on the user (`RJ/wake.ts` L40–L53); Rust plans service,
  wakelock and alarm (`CORE/waker.rs` L57–L73, `GRACE_MS` 120 s, `HEARTBEAT_MS` 60 s); Kotlin arms one
  `setExactAndAllowWhileIdle` RTC alarm (`ui/android/.../lifecycle/Waker.kt` L140–L145) and re-arms it after boot
  (L96–L103).
- **Awake cap:** after `AWAKE_CAP_MS` (1 h) of background work with no UI, the plan goes `OFF`, which **cancels the
  alarm**, and nothing resumes until the app is opened or **Keep going** is tapped (`CORE/app.rs` L42–L71,
  L1588–L1636).
- **Grants are runtime-wide.** Rust does not know which conversation a host call comes from; the gate sends
  `{taskId, tool, requests, agentSays}` (`RJ/approvals.ts` L216). Architecture §7.3: "No per-extension enforcement.
  Grants apply to the whole runtime" (L335); a conversation tag "would be advisory" (L338); "A host call of no tool call
  (hooks, background tasks) fails with CapabilityRequired" (L372).

## The shared foundation

### F1. The tree model

**Nodes and edges.** A node is a Durable conversation. Its edges are Durable's own:

| Edge | Source | Meaning | Made by |
|---|---|---|---|
| `parent = {conversationId, at}` | `ConversationRecord.parent` | History through entry `at` is inherited | `fork` / `tx.forkConversation` |
| `owner = {conversationId, taskId}` | `ConversationRecord.owner` | Created by task `taskId` of that conversation; aborted and awaited with it | `createConversation({ownership: {kind: "task", taskId}})` |

A node has at most one of each in practice (PiDroid never forks a task-owned node with task ownership).

**Kinds.** PiDroid labels each node, because Durable cannot tell a retry from a fork, or a subagent from a scheduled
run:

| Kind | Edges | Made by | In the list |
|---|---|---|---|
| `chat` | none | New conversation, or "New conversation as <role>" | yes |
| `fork` | `parent` | Phase 8 "Fork from here" | yes, with "forked from" |
| `alt` | `parent` (or `altOf`, below) | Phase 8 retry and edit | no: reached through the switcher on its thread |
| `subagent` | `owner` (a `pi.tool` task) | Phase 7 `subagent` tool | no: reached from the tool row |
| `scheduled` | `owner` (a `pidroid.schedule` task) | Phase 9 occurrence | no: reached from the schedule and its notice |
| `child` | `owner`, unknown task | an extension's raw `tx.createConversation` | no: reached from the owner's breadcrumb only |

**Documents.** The current `pidroid.conversations` session document is replaced by two documents (a new kind, so a
data directory that has the old one is refused at boot with "delete the data directory", as the adapter already
refuses storage with a root conversation; `CLAUDE.md` data policy):

1. **`pidroid.tree`**, session scope, `history: "latest"`, the listable rows: today's fields (`id`, `title`,
   `createdMs`, `updatedMs`, `pinned`) plus `kind`, `parent?` and `owner?` (mirrors of the record), `thread?` (the
   thread an `alt` belongs to) and `hidden?`. Top-level rows (`chat`, `fork`) keep today's cap of 500. Child rows are
   **not** in this document; they would crowd it out.
2. **`pidroid.node`**, conversation scope, `fork: "initial"` (a fork does not copy it; `PDT` L761), written for
   **every** node in its creating commit:
   - `kind`, `role?` (the role name and its capability ceiling, [F5](#f5-capabilities-and-approvals-for-child-runs-agent-roles)),
     `title?` (children: e.g. the subagent's task, the schedule's label), `requestId?` (the request that made it,
     [F3](#f3-idempotent-request-ids)), `schedule?` (`{taskId, occurrence}`);
   - `branches: Record<EntryId, ConversationId[]>`: the `alt` and `fork` nodes made at each of **this conversation's
     own** entries. This is the branch index Durable lacks.

**Writing them.** Both are written by `conversationCreated` (`PDH` L742–L746, which runs in every create and fork
commit, a tool's raw `tx.createConversation()` included, and receives the `ConversationRecord`), so no node can be
missed: it derives a default kind from the edges (`chat` / `fork` / `child`). The code that creates a node then sets
the precise kind, role and labels **in the same commit** (document writes are allowed after table writes, `PDH`
L870–L874). For a fork at entry `at`, the branch is recorded on the `pidroid.node` of `entry(at).conversationId`
(`PDT` L446–L448), the conversation that actually wrote that entry, so a retry made inside a branch, at an entry the
branch inherited, groups with the alternatives already made there.

**Reading them.**
- Children of a node: `scanConversations({ownerConversationId})` (`PDT` L790–L795), the upstream index, with each
  child's `pidroid.node` for its kind and title. While the owner task lives, `watchTaskGraph` adds its live status.
- Alternatives at an entry: `branches[at]` of the entry's writer, plus the writer itself.
- Breadcrumb: follow `parent` and `owner` up to a top-level row.

**Opening any node.** `conversationFor` accepts any conversation whose `pidroid.node` exists (any node PiDroid or an
extension made), not only listed rows. Root stays refused. Rust's id checks are unchanged.

**Submitting to nodes.** `chat`, `fork`, `alt`: as today. `subagent` and `scheduled` while their owner task lives:
read-only in the UI (Stop only, [OQ-9](#open-questions)); after it ends, the user may continue them like any
conversation (they are ordinary conversations, `PDH` L120–L126).

### F2. How the UI shows branches and child runs

- **The list** shows top-level rows (`chat`, `fork`). A `fork` row's subtitle is "Forked from <title>". A thread with
  alternatives shows once: the row points at the alternative opened last (stored in `pidroid.tree` as the thread's
  `current`).
- **Alternatives switcher** (Phase 8), as in ChatGPT and Claude: where an entry has alternatives, a `‹ 2/3 ›` control
  sits on the message that differs. Switching opens the sibling conversation through `open_conversation` and keeps
  the scroll position at that message. Retry alternatives sit on the assistant reply; edit alternatives sit on the
  user message.
- **Header breadcrumb** on any non-top-level node: "Subagent of <parent title> ›", "Scheduled: <label> ›",
  "Alternative of <thread title>". Tapping opens the parent at the owning entry.
- **Child run rows in the parent transcript.** A `subagent` tool row (Phase 7) shows role, task, status and **Open**.
  Status comes from the child's `pi.live` (a second, small `LiveDoc` watch while the row is on screen) or, cheaper,
  the task graph's node state; the full child transcript is only shown when opened. A report input (kind
  `pidroid.report`, [F4](#f4-the-return-path-from-a-child-to-its-parent)) renders as a card "Report from <child>" with
  **Open**, not as a user bubble.
- **Inbox:** approval cards from a child show "Asked by subagent <role> in <parent title>" (advisory, [F5](#f5-capabilities-and-approvals-for-child-runs-agent-roles));
  finished scheduled runs and failed child runs add notices with **Open**.
- **Schedules screen** (Phase 9; not in the early slice, which has only the `schedule` section the model sees and a "scheduled" marker on feed entries): live schedules with next time, recurrence, target and **Cancel**; each one's past
  occurrences.
- **Feed:** unchanged in kind. Opening a child is a normal `open_conversation`; the single-feed design holds
  (the side-by-side backlog item is separate).

### F3. Idempotent request ids

Durable makes a **submission** idempotent per conversation and request id (`README` L129–L136, `PDT` L959). It does
**not** make a **fork or a creation** idempotent. PiDroid closes that gap with one rule:

> Every operation that creates a node records its request id in the new node's `pidroid.node` **in the creating
> commit**, and looks for it first in the same commit. Every submission it then makes uses a request id derived from
> the same id.

Grammar (all ids are short ASCII, valid for Durable's request-id rules, `CHANGELOG` 1.8.0 "Indexed strings"):

| Prefix | Form | Used by | Dedupe of the node | Dedupe of the submission |
|---|---|---|---|---|
| `ui_` | `ui_<16 hex>` | composer, as today (`CORE/ui/app.rs` L941–L955) | — | Durable |
| `act_` | `act_<16 hex>` | Phase 8 actions, minted by Rust per tap | scan `branches[at]` of the writer for a node whose `pidroid.node.requestId` matches, in the fork commit | `act_<hex>:submit` in the new node |
| `subagent:` | `subagent:<taskId>` | Phase 7 tool | `scanConversations({ownerTaskId})` (`EX/43` L67–L73) | `subagent:<taskId>` in the child (`EX/43` L80) |
| `report:` | `report:<reporterTaskId>` | reporters | — | in the parent (`EX/22` L117) |
| `sched:` | `sched:<scheduleTaskId>:<n>` | Phase 9, occurrence `n` (the early slice has one occurrence, `n` = 1) | the occurrence number in the task checkpoint, committed with the child ([Phase 9](#phase-9-scheduling)) | in the target |

Two consequences:
- **A double tap** on "Retry" mints two `act_` ids and makes two alternatives, exactly as two taps on Send send two
  messages. Rust debounces the button; the data stays correct either way.
- **A crash between "fork" and "submit"** leaves a node with its request id and no submission; the action's retry (or
  the reconcile at boot, below) finds the node and submits with the derived id. The user sees one alternative.

**Reconcile at boot.** A node whose `pidroid.node.requestId` has an `act_` prefix and whose derived submission is
missing (`submissionByRequest`, `PDT` L959) is finished by Rust's next call for that action, or left as an empty
alternative if the user never retries; nothing runs on its own.

### F4. The return path from a child to its parent

Three upstream patterns, one per shape of child:

1. **Foreground, parked** (Phase 7 subagent; `EX/43-subagent-waits.ts` L52–L86, `README` L432). The tool creates the
   child, submits with `notify: {taskId: api.taskId, key: "answered"}` and request id `subagent:<taskId>`, and returns
   `{kind: "sleep", signals: [SubmissionSettled.key("answered")]}`. On wake it reads the settled record and returns
   the answer text. The tool holds no process while the child works or waits on a card, so PiDroid's existing
   waiting-on-user logic covers it unchanged (`RJ/wake.ts` L40–L53: a sleep with no `until` waits only through its
   descendants). **Not** example 21's `await submission.wait()`, which holds the invocation (`EX/21` L88).
2. **Background, reported** (Phase 9 scheduled runs and background subagents; `EX/22` L62–L127). A conversation-owned
   `background: true` task owns the work, so the parent's Stop and idle waits do not reach it (`README` L925). A
   reporter task waits for the child's settled submission and posts the result to the parent with
   `whenBusy: "followUp"` and request id `report:<reporterTaskId>`. **Change from the example:** the input carries
   `entry: {kind: "pidroid.report", data: {from: <childId>, kind, status}}` (`PDH` L23–L28, L58), so the transcript
   shows a report card from data instead of parsing a `[subagent …]` text prefix (`EX/22` L106, L299). The model
   still sees an ordinary user message.
3. **Nowhere to report** (a scheduled run whose target is its own child, with reporting off). The schedule task
   tells Rust `scheduled_run_done {conversationId, scheduleTaskId, status}` through a host call that is **not** a
   capability (like `run_failed`, `RJ/harness-adapter.ts` L1060); Rust adds the Inbox notice. The notification is
   posted from JavaScript: `pidroid:device` `notify` with a `conversationId` is default-allow, so a background task
   may call it without a card. (An earlier version of this item said a background host call fails with
   `CapabilityRequired`; that holds only for capabilities that need a card. The early slice posts every schedule
   notification this way, see [Phase 9 early slice](#phase-9-early-slice-pr-146).)

Failure shapes are the same everywhere: an `unanswered` settled record (`aborted`, `run_failed`, `turn_limit`, …)
becomes an error result for a foreground tool (`EX/43` L56–L57) and a report with `status` for background work.

### F5. Capabilities and approvals for child runs; agent roles

**What can and cannot be enforced.** There are two layers, and only one is a boundary:

| Layer | Where | Holds against a prompt-injected model | Holds against malicious extension code |
|---|---|---|---|
| Tool surface: `extensions`, `tools`, `modelTools`, `instructions`, `maxTurns` (`PDH` L483–L525) | Durable, in the runtime | **Yes**: the model is offered only enabled tools, and scripts resolve only `callable` ones (`README` L437–L453) | No: extension code runs in the same runtime (architecture L331–L339) |
| Capabilities: grants and cards | Rust broker | Yes | Yes, for the runtime as a whole; **not per conversation** (L335, L338) |

**Can a subagent hold fewer permissions than its parent? Yes, by narrowing only.**

- **Tools.** A child's tool surface is set in its creating commit (`configure(tx, id, change)`,
  `PD/dist/harness/agent.d.ts` L15; `EX/43` L67–L72). The role's tool list becomes the child's **`tools`** (enabled),
  intersected with the parent's enabled tools, so neither the model nor its code-mode scripts can reach anything else.
  The `subagent` tool is removed from every child (`EX/21` L58–L61, `EX/22` L194–L195).
- **Capabilities: a ceiling Rust applies as a filter.** A role carries a capability ceiling (e.g. `fs:/workspace:read`,
  `fs:/files:read`, `net:*` read-only methods; no `device:*`). The runtime gate sends it with each `broker_check`
  (`RJ/approvals.ts` L216: add `ceiling`), Rust stores it on the call's lease, and every host call under that lease
  is checked against `grants ∩ ceiling`. A capability outside the ceiling is denied **without a card**, with the
  reason "outside role <name>". The ceiling is **runtime-supplied and therefore advisory against a compromised
  runtime**, but it can only narrow: a runtime that lies about it gets no more than the runtime-wide grants it already
  has. Against the realistic threat (a prompt-injected child model), it holds, because the model cannot change it.
- **Never wider.** A child's ceiling is its parent's ceiling intersected with the role's (stored in the child's
  `pidroid.node`). A child of an unrestricted conversation gets the role's ceiling.
- **Grants a child's card mints are runtime-wide.** Rust cannot scope them to the child (it does not know the
  conversation). So a child's card says who asks ("Subagent *reviewer* in *<parent title>*", marked as the agent's
  claim, like "the agent says"), and its **default** scope choice is **Once**. The user can still pick 1 hour or Always.
- **True per-conversation enforcement** needs Rust-derived conversation identity: the two-actor architecture
  (Phase 11, `post-v1-backlog.md`). The ceiling design keeps the same shape, so Phase 11 moves the check without
  changing roles.

**Agent roles.** Prior art: Pi coding agent's subagent example defines agents as Markdown with YAML front matter,
`name`, `description`, `tools`, `model`, and the body as the prompt; an omitted model inherits the caller's
(`PCA/examples/extensions/subagent/README.md` L125–L140, `agents.ts` L11–L19, `agents/reviewer.md` L1–L11). Its own
note: "Assume tool permissions are not perfectly enforceable" (`reviewer.md` L11). PiDroid follows that format, as
it did for prompt templates (`/files/prompts/<name>.md`, plan 2f):

```markdown
---
name: reviewer
description: Reads code and reports problems. Never edits.
tools: read, grep, find, ls          # becomes the child's `tools`, ∩ the parent's
model: anthropic/claude-sonnet-4-5   # optional; omitted = the parent's current model
thinking: medium                     # optional
capabilities: fs:/workspace:read, fs:/files:read   # the ceiling; omitted = the parent's
max-turns: 30                        # optional; default 50 for subagents
---
You are a careful code reviewer. ...
```

- **Where:** `/files/agents/<name>.md` (user and agent editable, as skills and prompts), plus built-in roles shipped
  read-only in the resource pack (a read-only `reviewer`, a `researcher` with `net` reads and no writes, and
  `scheduler`-style roles later). Because a role can only narrow, an agent-written role cannot raise anything; its
  prompt is as trusted as any prompt the agent writes.
- **Used two ways** (owner, backlog "Agent roles"): as the `role` argument of the `subagent` tool, and as "New
  conversation as <role>" in the new-conversation sheet, which applies the same `AgentChange` and ceiling to a `chat`
  node.
- **Applied once.** A role is resolved and copied into the node (`pi.agent` through `configure`, the ceiling into
  `pidroid.node`) at creation. Editing the file later does not change existing nodes.

**Scheduled runs and approvals.** Nobody is watching a 03:00 run. Its tool calls go through the same gate; an `ask`
card parks the call, Android shows the approval notification (unlock required, architecture §7.3 "Approval UI"),
and the waiting-on-user rule lets the process stop until the answer (architecture L266). Creating a schedule needs its
own card ([Phase 9](#phase-9-scheduling)).

### F6. Scheduled runs and the Waker

**The chain needs no new mechanism.** A schedule task ends a phase with `runtime.sleepUntil(next, checkpoint)`
(`PDT` L327). Durable's `wake().at` becomes the earliest sleep; `onWake` reports it (`PDH` L760–L769); the adapter arms
its timer and reports to Rust (`RJ/harness-adapter.ts` L262–L279); `waker::plan` returns an alarm-only plan for a sleep
past the 2-minute grace (`CORE/waker.rs` L64–L71); `Waker.kt` arms the exact alarm (L140–L145); the alarm starts the
service, Rust boots the agent, and `resume()` runs the due task. A far sleep counts as waiting (`RJ/wake.ts` L47), so
with no UI the agent closes cleanly in between (architecture L266) and the alarm stays armed.

**What must change:**

1. **The awake cap must not cancel a schedule.** Today the cap's pause applies `WakePlan::OFF`, which cancels the
   alarm (`CORE/app.rs` L42–L71). A daily run would then never fire again until the app is opened. Fix: the runtime's
   wake report gains `alarmAt`, the earliest sleep of a `pidroid.schedule` task (read from `inspect()`, `PDH`
   L942); under the pause Rust keeps an alarm-only plan at `alarmAt`; when that alarm fires, the pause clears and a new
   cap window starts. A user Stop still pauses everything (item 3). Retry backoffs and polls stay paused, as today. `alarmAt` is runtime-supplied; a lying
   runtime can only wake the phone at times it could already ask for without the cap.
2. **Notifications come from JavaScript** through `pidroid:device` `notify` with a `conversationId`, which is default-allow and works from a background task ([F4](#f4-the-return-path-from-a-child-to-its-parent) item 3). Rust still adds the Inbox notice for a failed child run.
3. **Task Manager Stop still wins.** After a user-requested stop Rust does not auto-resume (architecture L267), so
   schedules wait until the app is opened. Accepted; the Schedules screen shows "paused since you stopped the app".
4. **Clock.** Durable stores deadlines on `now` (default `Date.now`, `PDH` L748–L751); Kotlin arms RTC alarms on
   `System.currentTimeMillis`. Both are the wall clock, so they agree. A user changing the clock moves both; a time
   zone change does not move a stored instant ([F7](#f7-recurrence)).
5. **Precision.** `setExactAndAllowWhileIdle` can be deferred by minutes in Doze (architecture L260). Schedules are
   minute-granular and the UI says "around 09:00". `setAlarmClock` stays unused (it shows the status-bar icon).

### F7. Recurrence

Upstream has none (see the baseline), so PiDroid designs it.

**Shape.** (The sketch below is the full design; the early slice builds only the one-shot path, see
[Phase 9 early slice](#phase-9-early-slice-pr-146).) One durable task per schedule, `pidroid.schedule`, conversation-owned with `background: true` by the
conversation that created it (`PDT` L391–L411), so Stop in that conversation does not cancel it and idle waits ignore
it. Its input is the schedule; its checkpoint carries the occurrence number `n` and the next due time.

```text
wait(n, due)    : sleepUntil(due, {phase: "fire", n, due})
fire(n, due)    : if a previous occurrence still runs → skip (overlap rule) → go to plan(n+1)
                  target "new": commit { create child (owner = this task), pidroid.node{kind: scheduled, occurrence n},
                                         checkpoint {phase: "deliver", n, child} }
deliver(n, c)   : commit { admit(input, requestId "sched:<task>:<n>", notify → reporter or self),
                           sleeping until next(n+1) with checkpoint {phase: "fire", n+1, due'} | terminal }
```

The admission and the re-arm are **one commit** (`PDH` L120–L126; admission first, `PDH` L870–L874), so a crash never
delivers twice or loses the next occurrence; a rerun of `deliver` finds the admitted submission by request id
(`README` L129–L136).

**Recurrence spec** (what the agent passes; small on purpose):

```ts
type When =
  | { at: string }                                        // one shot, local date-time, e.g. "2026-12-08T09:00"
  | { every: { minutes: number } }                        // interval, minimum 30
  | { daily: { time: "HH:MM"; days?: ("mo"|"tu"|"we"|"th"|"fr"|"sa"|"su")[] } }
  | { monthly: { day: number; time: "HH:MM" } };          // day 1–28, or -1 for the last day
type Schedule = { label: string; prompt: string; when: When; until?: string; count?: number;
                  target: "new" | "this"; role?: string; report?: boolean };
```

**Time zones.** QuickJS has no `Intl` time zones (`RJ/intl-polyfill.ts` L1–L3, en-US only), so the next occurrence is
computed in **Rust** by a pure host call `schedule_next(when, after_ms) -> Option<ms>` with the phone's zone (the early slice ships the one-shot half, local time to instant and back; see [Phase 9 early slice](#phase-9-early-slice-pr-146)). Rust
uses **`jiff` 1.1.1** (1.1.0 when this was written): widely used (`CLAUDE.md` Rust rule), it reads Android's zone name from
`persist.sys.timezone` (`jiff-1.1.0/src/tz/system/android.rs` L14) and Android's concatenated tzdata by default
(`Cargo.toml` L81–L89 default features include `tzdb-concatenated`; `src/tz/db/mod.rs` L109–L111, L298–L308). Local
wall times follow DST correctly; a gap time (02:30 on a spring-forward day) runs at the next valid instant; a repeated
time runs once, at its first occurrence (jiff's compatible disambiguation).

**Rules** (all PiDroid's; recorded as rulings):
- **Missed occurrences coalesce:** a phone that was off runs **one** late occurrence on wake, marked late when more
  than 15 minutes past, then computes the next from now. No catch-up storm.
- **Overlap:** if the previous occurrence's run is still busy, the new one is skipped and recorded.
- **Zone changes:** the next due time is recomputed at each fire, so a trip shifts at most one occurrence. No
  `TIMEZONE_CHANGED` receiver in Phase 9 ([OQ-14](#open-questions)).
- **Limits:** interval at least 30 minutes; at most 20 live schedules across the app; a one-shot is due at least 1 minute and at
  most 366 days ahead; `count`/`until` end a recurring one; **cancel is a signal** (`schedule.cancel`) the schedule task
  waits on, because a tool cannot call `abortTask` on another task (`ToolExecutionApi` has no such method; the task's
  `abort` hook stays for host aborts). A cancel during a run stops the delivery and sends no report.

### F8. Deletion readiness

PR #12562 (open) deletes "the conversations, their forks and the conversations their tasks own" (research B4). The
tree matches that unit: a node's subtree is its `parent` descendants plus its `owner` descendants. Until it ships:
- **Hide** replaces delete: `pidroid.tree.hidden` for top-level rows, `pidroid.node.hidden` for others. Hidden nodes
  keep their storage.
- **No custom purge** (`CLAUDE.md`, research B4).
- When it ships, deleting a node deletes its subtree upstream, and PiDroid removes the matching `pidroid.tree` row and
  branch-index entries in the same flow, plus attachments, pins and surfaces (backlog "Delete conversation").

## Phase 7: subagents and agent roles

Adds on top of the foundation:

1. **Roles** ([F5](#f5-capabilities-and-approvals-for-child-runs-agent-roles)): the loader for
   `/files/agents/*.md` and the built-in roles; "New conversation as <role>"; a Settings page listing roles
   (read-only view of built-ins, edit opens the file).
2. **The `subagent` tool** (built-in extension `subagent`), `replay: "safe"`, foreground parked
   ([F4](#f4-the-return-path-from-a-child-to-its-parent) item 1):
   - arguments `{task: string, role?: string, title?: string}`;
   - creates the child in one commit: `tx.createConversation({ownership: {kind: "task", taskId}})`, `configure` with
     the role's `AgentChange` minus `subagent`, `pidroid.node {kind: "subagent", role, ceiling, title}`;
     `api.details({conversationId})` for the UI (`EX/21` L83);
   - several calls in one round run in parallel (`toolExecution`), each its own child; at most 4 live subagents per
     parent (a fifth call returns an error result asking to wait);
   - `maxTurns` from the role (default 50, inherited semantics `PDH` L510–L515).
3. **Ceiling in the broker**: `broker_check` carries `ceiling`; Rust stores it on the lease and filters
   ([F5](#f5-capabilities-and-approvals-for-child-runs-agent-roles)). Approval cards name the asking subagent.
4. **UI**: the subagent tool row with live status and **Open**; the child page with breadcrumb and Stop, composer
   disabled while the owner task lives.
5. **Stop semantics** come from Durable: Stop in the parent aborts its foreground children (`README` L921–L923); Stop
   in the child aborts only the child's run, and the parent's tool returns "Subagent ended: unanswered (aborted)".

Not in Phase 7: background subagents (Phase 9, [OQ-5](#open-questions)), nested subagents, `discoveryCatalog`
primers (unreleased; revisit when Durable ships it).

## Phase 8: per-message actions

Adds on top of the foundation:

| Action | On | Durable operation | Node |
|---|---|---|---|
| **Copy** | any user or assistant message | none: Rust asks the runtime for the **full** entry text (`entryText(conversationId, entryId)`, since the feed is capped at 256 KiB) and Flutter writes the clipboard | — |
| **Retry** | the final assistant reply of a turn | `fork(U, {ownership: ownerless, agent: <parent's current model and level>})` where `U` is the turn's user entry, then `submit({type: "continue", requestId: act_…:submit})` (`PDH` L66–L77: a context ending in a user message is owed an answer) | `alt`, grouped on the reply |
| **Edit** | a user message | `fork(P)` where `P` is the entry before the user entry, then `submit({type: "input", content: <edited>})`; for the first message (no `P`), `createConversation` with the parent's agent and `altOf` in `pidroid.node` | `alt`, grouped on the user message |
| **Fork from here** | a user message or a final assistant reply | `fork(at)`; composer empty (user message: its text is put in the composer, as Pi's `/tree` does, `PCA/docs/sessions.md` L46) | `fork`, listed |

- **Fork points** are only settled entries: user messages and assistant replies with no pending tool calls. Forking at
  an assistant entry with tool calls would leave a context ending in unanswered calls (`PDH` L66–L72).
- **Model of a fork:** the parent's **current** model and thinking level, passed as `agent` on `fork`, because Durable
  otherwise uses the model as of the entry (`README` L883) and the picker would surprise the user ([OQ-3](#open-questions)).
- **Retry re-runs tools.** A retried turn may call side-effecting tools again; `Once` grants were consumed, so a new
  card appears. The UI does not warn beyond that.
- **Naming:** the existing failed-run button (`retryConversation`) is relabelled "Try again"; "Retry" means the
  per-message action.
- **Delete** stays out (non-goal); **Hide** is offered on `fork` and `alt` nodes.
- **Architecture Appendix B** row "fork/clone: skip tree navigation" (L1024) is superseded by the switcher.

## Phase 9: scheduling

Adds on top of the foundation:

1. **Built-in extension `schedule`** with tools `schedule_create`, `schedule_list`, `schedule_cancel` and the task
   definitions `pidroid.schedule` and `pidroid.reporter` in `Extension.tasks` (`PDH` L449), so sleeping schedules
   resume after a restart once the extension is installed (`EX/22` L210–L212).
2. **`schedule_create` needs a card.** It declares the capability `write /schedules/<conversationId>` (the `/schedules`
   capability root; default **ask**; an answer may allow it once, for this conversation or for an hour, never always),
   with the label, time, message, prompt, start and report as the card's concrete parameters, so the user sees exactly
   what will run unattended. Agent runs (a request with a `prompt`) are granted apart from reminders
   ([Phase 9 early slice](#phase-9-early-slice-pr-146), "Capability"). (The design first named this `schedule:create`,
   written before the path model.) This is the main defence against a prompt-injected agent planting persistent work
   ([Risks](#risks) R2).
3. **The schedule task** ([F7](#f7-recurrence)): target `new` (default for recurring) creates one `scheduled` child per
   occurrence, owned by the schedule task and started from the role or the creating conversation's agent; target
   `this` (default for one-shot "remind me / continue this later") admits the prompt into the creating conversation
   with `whenBusy: "followUp"` and `entry: {kind: "pidroid.scheduled-input"}`.
4. **Results** ([F4](#f4-the-return-path-from-a-child-to-its-parent)): with `report: true`, a reporter posts a
   `pidroid.report` input to the creating conversation; always, `scheduled_run_done` makes Rust add an Inbox notice
   and, in the background, a notification with **Open**.
5. **Wake fixes** ([F6](#f6-scheduled-runs-and-the-waker)): `alarmAt` in the wake report and the cap's
   alarm-only plan; `schedule_next` in Rust with `jiff`.
6. **Background subagents** (example 22 shape) reuse the anchor and reporter: the `subagent` tool gains
   `background: true`, which creates the child under a conversation-owned background anchor and reports with
   `pidroid.report`.
7. **UI:** the Schedules screen (from the drawer and Settings), schedule cards in the transcript where one was
   created, occurrences listed under each schedule, Inbox notices.

### Phase 9 early slice (PR #146)

A one-shot slice of Phase 9 ships first, as the `schedule` built-in (`runtime-js/src/builtins/schedule/`). It replaces
the PR's earlier `scheduled-actions` built-in. Epic `pid-zjnl`. Where this differs from the text above, this
subsection is what was built (owner, 2026-12-19, PR #146 review); the sections above keep the full design.

**In the slice:** one-shot schedules delivered into the creating conversation (the design's `target: "this"`), the
`/schedules` capability root and its card, jiff time-zone host calls, the awake-cap alarm (`alarmAt`), the notification
tap as a durable signal, and a "scheduled" marker in the feed.
**Left in `pid-zjnl`:** recurrence (`every`, `daily`, `monthly`, `schedule_next`, coalescing, overlap), `target: "new"`
children with the reporter, background subagents, the Schedules screen and transcript schedule cards, a Start button
for `on_open` items, the fake-clock emulator journey, and showing a user Stop's effect on schedules.

**Names.** Extension `schedule`; tools `schedule_create`, `schedule_list`, `schedule_cancel`; task `pidroid.schedule`
(conversation-owned, `background: true`); document `schedule.items`; cancel signal `schedule.cancel`; request id
`sched:<taskId>:1`; entry kinds `pidroid.scheduled-input` (input the agent answers) and `pidroid.scheduled-notice`
(passive reminder entry). An item's id is `s-<taskId of the schedule_create tool call>`, which exists before
`createTask` returns, so a rerun of the tool call dedupes exactly. A forked conversation starts with no schedules.

**Capability.** `write /schedules/<conversationId>`, default ask; an answer may allow it once, for this conversation or
for an hour, never always. A request with a `prompt` runs the agent and is granted apart from a reminder, on
`/schedules/<conversationId>/run` (the [architecture design](2026-11-24-pidroid-v2-architecture-design.md), "Paths").
It replaces the design's `schedule:create`. The card shows Label, When, Message, Prompt, Starts and Reports back, with Message and
Prompt in full. The When row marks an `at` as local (`2027-01-05 09:00 (your local time)`); an `at` with `Z`, an
offset or seconds is refused before any card is shown, and so is a local time the clocks skip (a daylight-saving
gap), with the nearest valid time named in the refusal. The request carries the raw local `at`
(`YYYY-MM-DDTHH:MM`, at most 16 characters) beside `when` and `zone`, so the broker makes that refusal before the card,
in `zone` or, without one, the broker clock's zone, with the same jiff resolution as `time_resolve`. The tool
repeats the check when it runs, in case the zone data changes between the card and the run. With a `zone` the row shows it instead
(`2027-01-05 15:00 America/New_York`); the broker refuses a `zone` that is not a known IANA name, or is over 64
characters, before any card.

**Tool arguments** (flat; recurrence will add flat fields): `label` (1-100 chars, required); exactly one of `at` (local
`YYYY-MM-DDTHH:MM` in the phone's zone, with no `Z` or offset) and `after` (`"20m"`, `"2h"`, `"1d"`); `zone?` (an IANA name such as `America/New_York`, only with
`at`: the zone `at` is in, for a time the user gives in another zone; absent means the phone's zone); `message?` (at most 1,000
chars, for the user); `prompt?` (at most 4,000, for the agent), at least one of the two; `start?: "due" | "on_open"`
(default `"due"`; `"on_open"` needs both `message` and `prompt`); `report?: boolean` (default false; needs `prompt`).

**Use cases.**

| Arguments | Behaviour |
|---|---|
| `message` only | Notification and a notice entry at the due time; no agent run |
| `message` + `prompt` + `start: "on_open"` | Notification at the due time; the prompt is delivered when the user taps it |
| `prompt` + `report` | The agent runs at the due time, then a notification shows the start of its reply |
| `prompt` alone | A silent run; nothing is posted |

Notifications are opt-in per schedule (a `message`, or `report: true`). The agent's prompt is never notification text.

**Time.** Rust host calls resolve local times in the phone's zone, or in the `zone` the model names (an unknown name is
refused, not read as UTC), with jiff 1.1.1, compatible disambiguation (a gap
time runs at the next valid instant, a repeated time at its first occurrence). The `schedule` section names the zone
and today's local date (text that changes once a day, so the prompt cache survives), and every time shown to the model
is local with the zone; a schedule made with a `zone` also has its time in that zone in the tool's result, and nothing
is converted on the card. Limits: at most 20 live schedules across the app; due at least 1 minute and at most 366 days
ahead.

**Cancel** is the signal `schedule.cancel` ([F7](#f7-recurrence)). The `on_open` wait listens on its own key,
`cancel-open`, because a Pi Durable sleep deadline expires the signal keys it lists, so the due sleep's `cancel` key
cannot be reused. A wait that is past its `until` but not yet woken is marked cancelled without a signal.

**Delivery.** The input uses `whenBusy: "followUp"` and `onAbort: "keep"`, and is admitted with `handle.admit(tx, ...)`
in the same commit as the status change (admission before any table write, Durable README L648-L660), so a crash or
rerun delivers exactly one input. A schedule cancelled while its task is waking delivers nothing.

**Notification tap.** A notification may carry `tap: {taskId, key}`. Tapping it opens the conversation and delivers
the `pidroid.notification-tapped` signal to that task under that key. The key is a 32-character lowercase hex nonce
made in the commit that enters the due phase and kept in the task checkpoint, so an app forging the launch intent
cannot guess it; a forged or stale tap wakes nothing. On Android the tap travels in the route string
`tap:<taskId>:<key>:<conversationId>` (key 16-64 characters of `[A-Za-z0-9_-]`, task id a decimal at most 2^53-1); the
shell holds a pending tap until core is running.

**`on_open` timing.** The reminder wait lasts until `max(dueAt, now) + 7 days`; on expiry the item is done with the
note "not opened". If the reminder cannot be posted, the prompt is delivered at once and the delivery text says the
reminder could not be shown.

**Report.** The text is the first paragraph of the agent's final reply (text blocks joined with blank lines), at most
300 code points, cut on a code-point boundary. The delivered input tells the agent that the first sentence of its reply
is shown in a notification. An empty reply reports `"<label>" finished.`. A run that settles without an answer, or does
not settle within 24 hours, reports `"<label>" didn't finish.` and the item is failed (a 24-hour timeout has the note
"no reply within a day") (a failed run stays queued under `afterFailedRun: "keep"`, and Rust
files its Inbox notice). A cancel during the run sends no report: the report wait lists a `Cancel` key of its own
(`cancel-report`), so the cancel ends the task at once and the item stops counting toward the live limit.

**Late deliveries** (owner ticket `pid-rmv0`, controller ruling 2026-12-21). After a user Stop the app does not resume
until it is opened, so schedules due in between run late. The app gets no chance to warn at Stop time and the runtime
is not running while stopped, so a "paused" line in the schedule section would never be seen. Instead the effect shows
where the user sees it: a schedule delivered late says so, and the wording is cause-neutral (a Stop, a phone that was
off, Android delaying the alarm: all look the same to the task). "Late" means the due work started more than 5 minutes
after `dueAt` (`LATE_AFTER_MS`). Then: a reminder's notification text (a message-only or `on_open` reminder) gets a
last line `Due <local HH:MM>, shown late because PiDroid wasn't running.` (with the date when it is not today in the
phone's zone; the message is cut, never the late line, to stay within 1,000 code points); the feed entry's data gains
`lateMs` (delivery minus `dueAt`) and the feed text reads `Scheduled: <label> (late)`; a prompt delivered right after
a late due phase tells the agent `This was due at <local time and zone> and is running late because PiDroid wasn't
running then.`; and the item's note gains `ran late`. An `on_open` prompt delivered after the user's tap is not marked
late, because the reminder was: its notice entry and notification say late, but the input entry carries no `lateMs` and
the delivered text no late sentence. An `on_open` whose reminder could not be shown delivers its prompt at once, and
that input is marked late like any prompt delivered at the due time.

**Awake cap.** The wake report gains `alarmAt`, the earliest sleep of a `pidroid.schedule` task. Under the cap's pause
Rust keeps an alarm-only plan at `alarmAt`, and that alarm clears the pause. A user Stop turns everything off
([F6](#f6-scheduled-runs-and-the-waker) item 3).

**Feed.** User entries gain the origin `scheduled`; the text is `Scheduled: <label>` (then ` (late)` when it was
delivered late), plus the message when there is one.

**Rulings against the design above.** F4 item 3 and OQ-21 said a background `notify` fails with `CapabilityRequired`;
it does not, and the notification is posted from JavaScript. F6 item 2 follows. F7's cancel by `abortTask` becomes a
signal. OQ-11's capability name changes. The wake report's `scheduledAt` is named `alarmAt`. Relative `after` times
are added to the one-shot `at`. The calendar built-in's time-zone work (`pid-q3sb`) reuses the same host calls.

## Phase split

**Recommendation: a foundation phase first, then the owner's order.**

| Phase | Content | Exit test |
|---|---|---|
| **7-0 Conversation tree** (new, before 7) | `pidroid.tree` and `pidroid.node` replace `pidroid.conversations` (old data refused); `conversationCreated` writes both; branch index; `conversationFor` opens any node; breadcrumb and read-only child page; `act_` request ids and the fork-then-submit helper with dedupe; `pidroid.report` entry kind in the feed; `entryText` for Copy; debug hooks for fork, alt and task-owned children | Emulator journey: debug-fork and debug-child nodes open, show breadcrumbs, survive a process kill mid fork-then-submit with one node and one submission |
| **7 Subagents and roles** | Roles, `subagent` tool (foreground, parked), ceiling filter in the broker, cards naming the child, tool row and child page | Journey: a `reviewer` subagent's write call is denied without a card; parent Stop aborts the child; a kill while the child waits on a card resumes with one child |
| **8 Per-message actions** | Copy, Retry, Edit, Fork from here, switcher, Hide | Journey: retry twice gives `‹ 3/3 ›`; edit of the first message; copy of a reply over 256 KiB is complete |
| **9 Scheduling** (the one-shot slice shipped early in PR #146, [below](#phase-9-early-slice-pr-146)) | `schedule` extension, card, schedule task, `schedule_next` (`jiff`), wake fixes, reporter, background subagents, Schedules screen | Journey with a fake clock: one-shot and daily fire across a process kill; awake-cap pause still fires the next occurrence; cancel stops a running occurrence |

Why a separate 7-0 rather than folding it into 7: Phase 7 is the owner's "own brainstorm" phase and should spend its
review on roles and the ceiling, not on list formats; and 7-0 changes a stored format, which `CLAUDE.md` says to do
once. Why not reorder to 8 before 7 (the research's dependency order): with 7-0 in place, Phase 8 needs nothing from 7
and Phase 7 nothing from 8, so the owner's order costs nothing. Phase 9 depends on 7-0 and on Phase 7's role loader;
its reporter is new there.

## Risks

| # | Risk | Weight | Mitigation |
|---|---|---|---|
| R1 | **No deletion.** Recurring runs make a conversation per occurrence; storage grows without bound | High for Phase 9 | 30-minute minimum interval, 20 live schedules, 1-minute minimum lead, `target: "this"` for light schedules, Hide; adopt PR #12562 when released ([F8](#f8-deletion-readiness)) |
| R2 | **Persistent prompt injection:** an injected agent schedules work that runs daily, unattended | High | `write /schedules/<conversationId>` card with the full message and prompt, Once only; Schedules screen with Cancel; scheduled runs still meet every card |
| R3 | **Ceilings are advisory against malicious extension code**; grants from a child's card are runtime-wide | Medium (accepted in §7.3 already) | Narrow-only design, Once as the child card's default, real enforcement with Phase 11's two actors |
| R4 | **The awake cap or a Task Manager Stop silences schedules** | Medium | `alarmAt` alarm under the cap ([F6](#f6-scheduled-runs-and-the-waker)); Stop shown on the Schedules screen |
| R5 | **PR #12562's API changes** before release | Low | Nothing in 7-0..9 calls it; only [F8](#f8-deletion-readiness) waits on it |
| R6 | **Retry repeats side effects** of tools in the retried turn | Medium | Cards for `ask` capabilities appear again; documented on the action |
| R7 | **Unattended spend:** subagents and recurring runs call paid models with nobody watching | Medium | `maxTurns` per role (default 50), at most 4 live subagents, schedule limits; consider the §12 background budget if use shows a need |
| R8 | **Parent-edge mirror drift:** Durable has no parent index, PiDroid's branch index could miss a fork | Low | `conversationCreated` runs in every fork commit with the record (`PDH` L742–L746), so the index is written atomically |
| R9 | **Feed cost of live child status** (a second watch per visible subagent row) | Low | Watch only rows on screen; fall back to task-graph state |
| R10 | **Forks keep the agent as of the entry** (model surprise) | Low | Pass the parent's current model on fork ([OQ-3](#open-questions)) |
| R11 | **Doze defers alarms** by minutes | Low | "Around HH:MM" in the UI; minute granularity |
| R12 | **Unreleased upstream helpers** (`discoveryCatalog`, example 21 L17) tempt the plan | Low | Not used; revisit when Durable releases them |
| R13 | **Task definition versions:** a changed `pidroid.schedule` definition blocks stored tasks (`task_too_old`) | Low before release | Pre-release data policy: bump, refuse old data dirs; after release, Durable's `migrate` |

## Open questions

Each with the recommended ruling. "OQ" numbers are for the plans to cite.

| # | Question | Recommended ruling |
|---|---|---|
| OQ-1 | Add a foundation phase before Phase 7? | **Yes, Phase 7-0** ([Phase split](#phase-split)). |
| OQ-2 | Retry: fork, or edit the context in place (`ContextEdit` omit, `PDT` L434–L445)? | **Fork.** One mechanism for retry, edit and fork; alternatives stay viewable; `ContextEdit` hides without a way back in the UI. |
| OQ-3 | A fork's model: as of the entry (Durable's default) or the parent's current choice? | **The parent's current model and level**, passed as `agent` on `fork`. |
| OQ-4 | Foreground subagent: hold the invocation (example 21) or park (example 43)? | **Park** (example 43): no process held, fits waiting-on-user. |
| OQ-5 | Background subagents in Phase 7 or 9? | **Phase 9**, where the anchor and reporter are built for schedules anyway. |
| OQ-6 | Nested subagents? | **No** in Phase 7 (depth 1, the `subagent` tool is removed from children, as all upstream examples do). |
| OQ-7 | Where roles live and in what format? | **`/files/agents/<name>.md`, Pi's front-matter format plus `capabilities`, `thinking`, `max-turns`**, and built-ins in the resource pack. |
| OQ-8 | Can a subagent hold fewer permissions than its parent, and how? | **Yes, by narrowing only:** Durable `tools` for the tool surface, a Rust-applied capability ceiling (`grants ∩ ceiling`, deny without a card) for capabilities; never wider than the parent. |
| OQ-9 | May the user message a running foreground subagent? | **No** in Phase 7 (Stop only); allowed once its owner task has ended. Background subagents (Phase 9) are messaged through the `subagent` tool by the agent. |
| OQ-10 | Where does a scheduled run execute? | **A new `scheduled` child per occurrence** by default for recurring schedules; **the creating conversation** by default for one-shot reminders. |
| OQ-11 | Does creating a schedule need an approval? | **Yes:** capability `write /schedules/<conversationId>`, ask; allowed once, for this conversation or for an hour, never always, with agent runs granted apart from reminders; the card shows label, when, message, prompt, start and report in full (the recurring slice adds recurrence, target and role). |
| OQ-12 | Should Rust keep its own registry of approved schedules and refuse unknown ones at fire time? | **No** for Phase 9: the runtime drives every wake anyway, so a registry would be advisory; revisit with Phase 11. |
| OQ-13 | Recurrence format and time-zone math? | **The small `When` union in [F7](#f7-recurrence), computed in Rust with `jiff` 1.1.1.** No RRULE until Phase 6's calendar brings one. |
| OQ-14 | React to time-zone changes before the next fire? | **No**: recompute at each fire; at most one occurrence shifts. |
| OQ-15 | Missed and overlapping occurrences? | **Coalesce missed into one late run; skip on overlap.** |
| OQ-16 | Limits? | **≥ 30 min interval, ≤ 20 live schedules, ≤ 4 live subagents per parent, `maxTurns` 50 default.** |
| OQ-17 | Should the awake cap's pause keep schedule alarms? | **Yes**, through `alarmAt` ([F6](#f6-scheduled-runs-and-the-waker)). |
| OQ-18 | Include "Edit message" in Phase 8 (not on the owner's list)? | **Yes**: same mechanism as retry, and Pi's `/tree` does it. |
| OQ-19 | Replace `pidroid.conversations` or extend it? | **Replace** with `pidroid.tree` + `pidroid.node` (new kinds) and refuse old data dirs (`CLAUDE.md`). |
| OQ-20 | Are child runs in the conversation list? | **No**: reached from the parent, the Inbox and the Schedules screen. |
| OQ-21 | How does a finished scheduled run tell the user? | **JavaScript** posts the notification through `pidroid:device` `notify` with `conversationId` (default-allow, so a background task may); Rust adds the Inbox notice for a failed run. Notifications are opt-in per schedule. |
| OQ-22 | How is a report from a child marked? | **`entry: {kind: "pidroid.report", data}`** on the input (`PDH` L23–L28), not a text prefix. |

## Architecture spec updates

At the end of Phase 7-0 and each later phase, edit the architecture spec:
- §7.1: the cap's alarm-only plan for `alarmAt` (Phase 9).
- §7.3: the capability ceiling (Phase 7); `write /schedules/<conversationId>` in the capability table (Phase 9); child cards naming
  their asker and defaulting to Once (Phase 7).
- §7.4: `pidroid.tree` and `pidroid.node` replace the conversation list document (7-0).
- §12: remove "Subagents" from "Subagents and plan mode" (Phase 7).
- Appendix B: "fork/clone" and "subagents" rows (Phases 8 and 7).

## Left to the planners

- Exact `pidroid.tree`/`pidroid.node` field limits and the Rust-side caps and checks for the new feed fields.
- The ceiling's capability syntax (reuse `CORE/broker/capability.rs` parsing) and how a ceiling intersects with
  `Target` kinds (`CORE/broker/grants.rs` L19–L38).
- Which built-in roles ship, and their prompts.
- The switcher's Flutter widget and scroll anchoring.
- The fake-clock harness for the Phase 9 journeys (Durable supports `now` and `setTimer`, `README` L164).
- Re-check upstream before each phase (`CLAUDE.md`): Durable releases after 1.8.0, PR #12562, `discoveryCatalog`.
