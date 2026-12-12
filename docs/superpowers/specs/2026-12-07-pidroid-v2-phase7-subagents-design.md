# PiDroid v2 Phase 7: Subagents, with agent roles (design)

- **Date:** 2026-12-07. Written without owner review (`CLAUDE.md`, "Autonomy between phases"). Every open question is
  decided under [Decisions](#decisions); the ones the owner should see are listed apart in
  [Owner-visible decisions](#owner-visible-decisions).
- **Builds on:** the [shared tree design](2026-12-07-pidroid-v2-conversation-tree-design.md) (`TREE`): F1 (nodes,
  `pidroid.node`), F3 (request ids), F4 item 1 (foreground, parked), F5 (roles and the ceiling) and its "Phase 7"
  section (L495–L519); and the [7-0 plan](../plans/2026-12-07-pidroid-v2-phase7-0-conversation-tree.md) (`P70`), whose
  rulings P5, P8, P9, P13 and P20 and design defects 4 and 8 (L748–L757) this phase closes or carries.
- **Fits:** the [Phase 4 design](2026-12-07-pidroid-v2-phase4-release-readiness-design.md) (`P4`): the runtime runs in
  the isolated `:runtime` process and every frame from it is hostile input (L380–L406); card arming and fidelity
  (W3, L186–L222); the spend-cap defaults of 300 requests and 100 MiB a day (W7, L250–L259); adversarial classes A, B,
  E, G and H (L483–L575).
- **Spec:** [architecture](2026-11-24-pidroid-v2-architecture-design.md) (`SPEC`) §7.3 (L308–L428), §12 "Subagents and
  plan mode" (L874), Appendix B "subagents" (L1039). This design does not edit `SPEC`; see
  [Architecture spec updates](#architecture-spec-updates).
- **Upstream checked 2026-12-07:**
  - npm `@earendil-works/pi-durable` and `pi-ai`: **latest 1.8.0** (`npm view … dist-tags`, modified
    2026-12-03), the pinned version. No newer release changes any answer below.
  - Upstream `main` is now **edd7b07** (2026-12-07 19:02 UTC), past `P70`'s e7138f1. Durable's `[Unreleased]`
    (`packages/durable/CHANGELOG.md` L3–L20 @ edd7b07) adds `discoveryCatalog(agent)` "so a subagent tool can start a
    child with the APIs its task needs" (L8) and bumps `pi.live` to version 4 with a retry `from` field (L12). Neither
    is used here; the first is a later option ([R7](#risks)), the second needs nothing until PiDroid upgrades.
  - pi-ai has **no agent or role notion**: its README and `dist` mention neither (grep for `subagent`, `persona`,
    `agent definition`); "agent" there is only the `User-Agent` header (`pi-ai/README.md` L441–L457).
- **Abbreviations:** `PD` = `runtime-js/node_modules/@earendil-works/pi-durable` (1.8.0); `PDH` =
  `PD/dist/harness/types.d.ts`; `PDT` = `PD/dist/types.d.ts`; `README` = `PD/README.md`; `EX` =
  `packages/durable/test/examples/` and `PCA` = `packages/coding-agent/` of the upstream clone `/home/user/ext/pi`
  @ edd7b07; `RJ` = `runtime-js/src`; `CORE` = `core/pidroid-core/src`.

## Contents

- [Intent](#intent) · [Goals](#goals) · [Non-goals](#non-goals) · [Anti-goals](#anti-goals)
- [Upstream: what exists for this](#upstream-what-exists-for-this)
- [Approaches](#approaches)
- [Design](#design): [D1 Roles](#d1-agent-roles) · [D2 The subagent tool](#d2-the-subagent-tool) ·
  [D3 Capabilities and approvals](#d3-capabilities-and-approvals) · [D4 Limits and spend](#d4-limits-and-spend) ·
  [D5 Cancellation](#d5-cancellation) · [D6 What the user sees](#d6-what-the-user-sees) ·
  [D7 Stored formats](#d7-stored-formats-and-versions)
- [Security](#security) · [Review focus](#review-focus) · [Testing](#testing) · [Risks](#risks)
- [Decisions](#decisions) · [Owner-visible decisions](#owner-visible-decisions)
- [What Phases 8 and 9 reuse](#what-phases-8-and-9-reuse) · [Architecture spec updates](#architecture-spec-updates) ·
  [Left to the planner](#left-to-the-planner)

## Intent

The main agent can hand a self-contained task to a **subagent**: a child conversation that runs with its own context,
usually under a narrower **agent role**, and returns its answer as the tool result. A role is a named prompt with a
fixed tool set, a capability ceiling and limits ("a read-only reviewer", "a researcher that may read the web and write
nothing"). The user can also start a conversation in a role. Both uses come from the owner's backlog
(`post-v1-backlog.md` L73–L75).

Phase 7-0 already gives every child a node, a breadcrumb and a read-only page. This phase adds the role, the tool, the
Rust-side narrowing, the limits, Stop, and the screens.

## Goals

1. **Delegate and get the answer back,** crash-safe and holding no process while the child works or waits on a card
   (`EX/43` L52–L86).
2. **A child never holds more than its parent:** fewer tools (Durable, enforced against the model), and a capability
   ceiling (Rust, as a filter). Nothing in a role can widen either.
3. **Roles the user has consented to.** A role's prompt starts conversations and its model spends money, so a role is
   used only after the user has reviewed its exact text, as skills are (`CORE/skills.rs` L1–L12).
4. **Same lifecycle as the main agent.** A subagent runs for as many turns as it needs and compacts when its context
   grows; spend is bounded only by Rust's daily cap and Stop (owner, 2026-12-07, [Q10](#decisions)).
5. **Stop that works:** for the parent turn, and for one child.
6. **Visible:** each subagent shows its role, task, status and spend in the parent transcript and opens to its own
   transcript.

## Non-goals

- **Background subagents** and the reporter (Phase 9, `TREE` OQ-5).
- **Nested subagents** (depth 1; `TREE` OQ-6).
- **Messaging a running subagent** from the UI (`TREE` OQ-9). After its owner task ends, its page is an ordinary
  conversation (`TREE` F1).
- **Chain and parallel modes as tool arguments** (`PCA/examples/extensions/subagent/README.md` L91–L97). The model gets
  parallelism by calling the tool several times in one round (Durable runs a round's calls in parallel by default,
  `README` L524; `PDH` L219), and a chain by calling it again with the last answer.
- **Agent-proposed roles** (a `propose_role` card). Deferred ([Q9](#decisions)).
- **Per-conversation enforcement in Rust.** It needs Rust-derived conversation identity, the two-actor architecture of
  Phase 11 (`SPEC` L338; `TREE` F5).

## Anti-goals

- **Widening through a role.** No role key may add a tool, a capability or a grant the parent lacks.
- **A role that is used without review.** An edited or new role file does nothing until the user reviews it.
- **Ceilings parsed or described by the runtime.** Rust parses a role's ceiling at review and owns every word of it
  that a card or header shows.
- **A second Harness or process per subagent** (Pi coding agent's model, `PCA/…/subagent/README.md` L7). Durable's
  ownership already gives abort, idle waits and crash recovery.
- **Migration code** (`CLAUDE.md`). New stored formats start at version 1 and refuse other versions ([D7](#d7-stored-formats-and-versions)).

## Upstream: what exists for this

| Need | Upstream | Use |
|---|---|---|
| Child conversation owned by the tool call | `createConversation({ownership: {kind: "task", taskId}})` in `api.commit`; "Aborting the call aborts the child"; "the parent is idle only once the child is" (`README` L885–L925) | As is |
| Wait without a process | `submit({notify: {taskId, key}})`, park on `SubmissionSettled.key(…)`, read the settled record on wake (`README` L261, L432; `EX/43` L52–L86) | As is (`TREE` OQ-4) |
| Crash-safe rerun | `replay: "safe"`, find the child with `scanConversations({ownerTaskId})`, request id `subagent:<taskId>` (`EX/43` L67–L84; `README` L899–L912) | As is (`TREE` F3) |
| The child starts as a copy of the parent's agent | `README` L506; `createAgent` (`PD/dist/harness/agent.d.ts` L24–L29) | Then narrowed with `configure` (`agent.d.ts` L15) |
| A role as agent state | `AgentState` `{model, thinkingLevel, extensions, tools, modelTools, instructions, maxTurns, compaction}` (`PDH` L483–L524); a reviewer conversation built from exactly these (`EX/27` L80–L93); a mode that narrows `tools` (`EX/26` L63–L64) | A role is an `AgentChange` plus PiDroid's ceiling and limits |
| Role file format | Markdown with front matter `name`, `description`, `tools`, `model`; body = prompt; omitted model inherits (`PCA/…/subagent/README.md` L125–L146; `agents.ts` L11–L19, L43–L60) | Same keys, plus PiDroid's ([D1](#d1-agent-roles)) |
| Trust of role files | Pi loads only user-level agents by default and asks before project-local ones: "repo-controlled prompts" (`PCA/…/subagent/README.md` L55–L65) | PiDroid's equivalent is review by hash ([D1](#d1-agent-roles)) |
| Turn limit | `maxTurns`; unset means no limit; children inherit the owner's agent (`README` L506, L508; `PD/dist/harness/generation.js` L1011, L1038) | **Not set** on a subagent (owner, 2026-12-07) |
| Compaction in a child | Automatic compaction is a harness setting, on by default (`DEFAULT_COMPACTION_POLICY.enabled: true`, `PD/dist/harness/agent.js` L11–L16, `resolveSettings` L49), read for every conversation at the threshold check (`PD/dist/harness/compaction.js` L140, L203–L217); a per-conversation `compaction` is stored in the agent and a task-owned child copies it (`agent.js` L175–L186; `README` L710–L757, "Children and forks inherit it") | **Nothing to set**: a child compacts exactly as the main agent does. PiDroid passes no `compaction` to the harness settings (`RJ/harness-adapter.ts` L445), so the Durable defaults apply to both |
| Spend per conversation | `pi.usage` per conversation, `harness.usage()` sums them (`README` L1015–L1021; `PD/dist/harness/usage.d.ts` L5–L12; `PDH` L961) | Display only (the row's tokens) |
| Blocking a call | `beforeTool` → `{block}`; nested calls carry `parent` (`README` L773, L786–L817; `PDH` L1087–L1092) | Role guard ([D2](#d2-the-subagent-tool)) |
| **A tool result can add enabled tools** | `ToolControl.addTools` (`PDH` L137–L139) appends to an array `tools` (`PD/dist/harness/agent.js` L71–L101, applied in `generation.js` L1007–L1016); `tool_search` uses it (`README` L453) | **A widening path a role must close** ([D2](#d2-the-subagent-tool)) |
| No spend budget, role registry or depth limit in Durable | grep of `PDH`, `PDT` for `budget`, `maxCost`, `maxTokens` finds only thinking budgets (`PDH` L587–L588) | PiDroid designs the role registry and depth; it adds no spend budget (owner, 2026-12-07) |

## Approaches

### Where the role's capability ceiling comes from

| | A. Tools only | B. Runtime-supplied ceiling (`TREE` F5 as written) | **C. Rust-reviewed role record** |
|---|---|---|---|
| What narrows capabilities | Nothing; only the tool surface | The runtime sends ceiling strings with each `broker_check` | The runtime names the role digests in force; Rust looks up the ceilings it parsed and stored when the user reviewed those roles |
| Against an injected model | Tools hold; a permitted tool can still do anything its capabilities allow (a reviewer's `bash`-like tool can write) | Holds | Holds |
| Against compromised runtime code | Nothing | Advisory (can only omit, never widen) | Advisory (same) |
| Who parses the ceiling and writes the card's words | — | Runtime | **Rust** |
| Consent to the role's prompt and model | None | None | **Review by hash**, as skills |
| Phase 11 (Rust-derived identity) | Redesign | Move the check | Move the check; the record is already Rust's |
| Cost | None | Small | A record file and a Settings page, both copies of skills' |

**Picked: C.** Same strength as B against the runtime, but Rust owns the parsing and the text, and the review closes a
gap B leaves: a role file the agent wrote (`fs:/files:write` is one card, `SPEC` L350) could otherwise start a
user-launched conversation with a planted prompt. D (a separate process per subagent, as Pi coding agent does) is
rejected in [Anti-goals](#anti-goals).

### How spend is bounded

**Picked (owner, 2026-12-07): no per-subagent or per-reply budget.** Subagents follow the main agent's lifecycle:
no `maxTurns`, no token check, compaction when the context is long. The boundaries are Rust's daily cap
(`CORE/gateway.rs` L1-L13; `P4` W7), which counts every request whatever conversation made it, and Stop. The earlier
draft's turns-only, turns plus token guard, and Rust per-subagent options are dropped. (Rust could not count per
subagent anyway: it cannot tell which conversation a model request is for, `SPEC` L335-L338.)

## Design

### D1. Agent roles

**Format.** A role is a Markdown file with front matter. Pi's keys keep Pi's meaning; PiDroid adds the rest.

```markdown
---
name: reviewer                        # [a-z0-9-]{1,32}; must match the file name
description: Reads files and reports problems. Never edits.   # ≤ 200 chars, shown to the model and the user
tools: read, grep, find, ls           # Pi's key. The child's enabled tools, ∩ the parent's. Omitted: the parent's
model: anthropic/claude-sonnet-4-5    # Pi's key. Optional; omitted = the parent's current model and thinking level
thinking: medium                      # optional
capabilities: fs:/workspace:read, fs:/files:read   # the ceiling. Omitted: no ceiling of its own
---
You review ... (the body becomes the child's `instructions`, PDH L509)
```

- **Strict parsing, in Rust.** Unknown keys, a duplicate key, a value out of range, or a `name` that differs from the
  file name make the role **unusable**, with the reason shown in Settings. An unknown key is refused rather than
  ignored, because a later key may be a restriction.
- **Ceiling syntax.** A comma list of patterns over the capability families of `CORE/broker/capability.rs` L111–L119:
  `fs:<mount|*>:<read|write>`, `net:<origin>` or `net:*`, each optionally `:read` (GET and HEAD only),
  `mcp:<server>/<tool>` with `*` for either part, `device:<op>`, `surface:write`. `model:` and `secret:` are not
  filtered: model requests are not tool host calls, and a secret is only injected toward an origin the `net` or `mcp`
  pattern already admits. `capabilities: none` is the empty ceiling.
- **Where.** Built-in roles ship read-only in the resource pack under `/resources/agents/`, reviewed by construction:
  `general` (no narrowing; the default), `reviewer` (read tools; `fs:*:read` only) and `researcher` (`web_fetch` and
  read tools; `net:*:read`, `fs:/workspace:read`, `fs:/files:read`; no writes, no `device`). User roles are
  `/files/agents/<name>.md`, edited like prompt templates (`SPEC` L1035). A user role may not reuse a built-in's name.
- **Review.** As skills (`CORE/skills.rs` L1–L12): Rust hashes the file and keeps `config/roles.json`, outside the VFS
  and written only by the trusted UI. Settings → Roles shows each role, its prompt, its model and its ceiling **in
  Rust's words** ("Can read files in Workspace and Files. Cannot use the network, write, or use device features."), and
  a Review button. Reviewing stores, per digest, the parsed role: the `AgentChange` fields, the ceiling and the display
  name. A changed file shows "Changed since review" and is not offered until reviewed again.
- **Discovery by the runtime.** A host function `roles_list` returns the reviewed, on roles with digest, parsed fields
  and body, from the same read the hash was computed over (the `skills_check` pattern, `CORE/skills.rs` L13–L19).
  The runtime never parses role files itself.
- **Applied once** (`TREE` F5). Creating a node in a role copies the role's `AgentChange` into `pi.agent` with
  `configure` and writes `role: {name, digest}` and the effective `ceiling: [digest…]` chain into `pidroid.node` in
  the same commit. Editing or deleting the file later changes no existing node. Rust keeps every reviewed digest's
  record (capped at 256 digests, oldest unused first), so an old node still resolves its ceiling.
- **Two uses** (backlog L73–L75): the `role` argument of `subagent`, and "New conversation as …" in the
  new-conversation sheet, which makes a `chat` node with that role's agent and ceiling.

### D2. The subagent tool

Built-in extension `subagent`, one tool, `replay: "safe"`, foreground and parked (`TREE` F4 item 1):

```ts
subagent({ task: string, role?: string, title?: string })   // task ≤ 32 KiB; title ≤ 80 chars
```

**Start** (one `api.commit`, the `EX/43` L67–L73 shape):
1. `scanConversations({ownerTaskId: api.taskId}, 1)`; if found, reuse it (rerun after a crash).
2. Check the depth ([D4](#d4-limits-and-spend)): a subagent cannot start one; on a breach, return an error result and
   create nothing.
3. Resolve the role from `roles_list` (default `general`). Unknown or unreviewed: error result
   `Unknown role "<name>". Roles: …`. A model the role names that has no configured route: error result
   `Role "<name>" uses <model>, which is not set up`.
4. `tx.createConversation({ownership: {kind: "task", taskId: api.taskId}})`, then `configure` with the role's
   `AgentChange`:
   - `tools`: an **array**, the role's list ∩ the parent's enabled tools, minus `subagent`. With no list in the role:
     the parent's enabled tools minus `subagent`;
   - `extensions`: the parent's selection plus `pidroid.role-guard`;
   - `instructions`: the role body; `model`/`thinkingLevel` if set. **Not set:** `maxTurns` and `compaction`, so the child keeps what it copied from the
     parent (no turn limit; compaction by the harness settings, as the parent's, `README` L506, L710-L757).
5. Write `pidroid.node {kind: "subagent", title, role, ceiling, requestId: "subagent:<taskId>"}`.
6. `api.details({conversationId})` for the UI (`EX/21` L83), then `submit({type: "input", content: task,
   requestId: "subagent:<taskId>", notify: {taskId: api.taskId, key: "answered"}})` and park on
   `SubmissionSettled.key("answered")`.

**Wake.** Read the settled record (`PDT` L495–L540):
- `done`: the answer entry's text blocks, cut at **64 KiB** with "… (cut; the full answer is in the subagent's
  conversation)".
- `unanswered`: an error result `Subagent ended: <reason>` (`aborted` reads "stopped by the user"; a model error reads
  its detail, e.g. "Compaction failed: …", `README` L759).

The tool returns **no `usage`**: `harness.usage()` already sums the child (`PDH` L961), so passing it up would count it
twice (`README` L391 says the same of nested calls).

**The role guard** (`pidroid.role-guard`, selected in every role node and every subagent):
- `beforeTool` blocks any call, nested ones included, whose tool name is not in the node's `pi.agent.tools` **as
  written at creation**, which the guard reads from `pidroid.node.role.tools`. This closes `control.addTools`
  (`agent.js` L77–L101): a tool result, `tool_search`'s or an extension's, can append names to an array `tools`, and
  the guard blocks them anyway. Block text: `Not available to role <name>`.
- `beforeTool` blocks `subagent` in every subagent node (depth 1, belt and braces with step 4).
- Against compromised extension code the guard is advisory, as every runtime check is (`SPEC` L331–L333); Rust's
  ceiling is the backstop.

**Failures of the child** reach the user through the parent's tool row and the parent model's error result. `run_failed`
keeps refusing unlisted conversations (`CORE/agent.rs` L3623–L3648; `P70` P20, defect 8): for a foreground child the
parent run is what the user waits on, and the parent's own failure files the notice. Refusing unlisted ids also keeps a
runtime from filing notices for arbitrary ids. Phase 9 adds the notice path for background work
([What Phases 8 and 9 reuse](#what-phases-8-and-9-reuse)).

### D3. Capabilities and approvals

**One rule:** a host call of a node with a ceiling chain is allowed only if **`grants ∩ ceiling₁ ∩ … ∩ ceilingₙ`**
allows it. The chain is at most two digests: a role chat's and, inside it, its subagent's.

- **Carrying the chain.** The gate's `broker_check` (`RJ/approvals.ts` L216) gains `roles: [digest…]`, read from the
  calling conversation's `pidroid.node.ceiling` (the hook knows its conversation; nested codemode calls ask like any
  call, plan 2c). Rust stores the chain on the call's lease (`CORE/broker/mod.rs` L182–L191), so every host call under
  that lease is filtered.
- **Resolution in Rust.** Each digest is looked up in `config/roles.json`. An unknown digest, or more than two, denies
  the call (`CapabilityDenied: unknown role`): fail closed. An empty chain is no ceiling.
- **Outside the ceiling:** deny **without a card**, audited, text `CapabilityDenied: outside role <name>: <capability>`
  (the name from Rust's record).
- **Inside the ceiling:** the normal modes (`SPEC` L345–L360). Standing grants (1 hour, Always) are runtime-wide
  (`SPEC` L335), so a child uses them within its ceiling. **Once never crosses:** a lease names one tool call's task
  (`CORE/broker/mod.rs` L182–L189), and a child's calls are other tasks, so a parent's Once covers nothing in the
  child.
- **Cards from a child** carry `asker: {kind: "subagent", role}` from the lease's chain. The card shows "Asked by
  subagent *reviewer*" in the advisory area, styled like "the agent says" (`SPEC` L378), because the runtime chose
  which digest to name. The scope selector **defaults to Once** for a child's card; 1 hour and Always stay available
  (`TREE` F5). Arming, overlay protection and fidelity are Phase 4's, unchanged (`P4` W3).
- **A role chat** uses the same chain with one digest. Its cards name no asker.
- **Never wider.** The chain only intersects. `general` has no ceiling, so a `general` child of a `reviewer` chat
  keeps the reviewer ceiling. A runtime that omits the chain gets the runtime-wide grants it already has.
- **Starting a subagent needs no card.** It reaches nothing the parent cannot, and its spend is bounded by
  [D4](#d4-limits-and-spend).

### D4. Limits and spend

| Limit | Value (default / max) | Enforced by | Holds against |
|---|---|---|---|
| Daily requests and bytes to model origins | 300 / 100 MiB (`P4` W7), every path | Rust gateway (`CORE/gateway.rs`) | Everything |
| Depth | 1 | Step 4 and the guard | Injected model |

- **No per-subagent turn or token limit, and no per-reply count** (owner, 2026-12-07; [Q10](#decisions)). A subagent
  runs like the main agent: as many turns as it needs, compacting when its context grows (the harness's automatic
  compaction applies to the child as to the parent; see [Upstream](#upstream-what-exists-for-this)). Spend is bounded by
  Rust's daily cap and by Stop.
- **No limit on subagents running at once** (owner, 2026-12-07: "drop the 4-at-once limit too"). **Depth 1 stays**
  (a subagent cannot start its own): it is a scope limit, not a spend guard, and nothing else depends on removing it.
- A `subagent` call from inside a subagent returns an error result (`Subagents cannot start subagents`). Nothing is
  created.
- **Shown (visibility for Stop):** the tool row shows turns (a count, no maximum) and tokens (and cost when the catalog has a price) from the child's
  `pi.live.run.turns` and `pi.usage`, so the user can see a long run and stop it. Settings → Budget is unchanged: Rust's daily counts already include children.

### D5. Cancellation

PiDroid has no per-conversation Stop today (`P70` P8, defect 4). This phase adds one for **every** conversation.

| Action | Durable operation | Effect |
|---|---|---|
| **Stop** on a busy conversation (replaces Send while a run is live) | `conversation.abort()` (`README` L887) | Queued inputs withdrawn, the run's tasks aborted bottom-up; parked `subagent` calls abort and their children with them (`README` L923, L955) |
| **Stop** on a subagent row, or on the child page | the child's `abort()` | Only the child's run ends; its submission settles `unanswered` (`aborted`); the parent's call wakes with "stopped by the user" and the parent run goes on |
| Task Manager stop | as today | Everything; no auto-resume (`SPEC` L267) |

- **Cards of aborted calls** are withdrawn through the existing `Broker::cancel_task` path (`CORE/broker/mod.rs`
  L11, L122). An answer that arrives later delivers nothing.
- **Crash or kill** while the child runs or waits on a card: the parked call and the child resume from storage; the
  rerun finds the same child and submission (steps 1 and 6). No second child, no second card.
- Stop is a UI action on the trusted channel to Rust, which asks the runtime to abort the named conversation. The
  runtime refuses an id that has no `pidroid.node`, like every open (`P70` P8). It needs no card: it only ends work.

### D6. What the user sees

- **Parent transcript, the subagent row** (replaces the generic tool row for `subagent`): role chip, title (or the
  first line of the task), status (*working*, *waiting for you* when a descendant is parked on a card, *done*,
  *stopped*, *failed: <reason>*), turns and tokens, **Open** and, while live, **Stop**. Status comes from one
  `watchTaskGraph` watch (`README` L961; `PDH` L967) held while the shown conversation has a live subagent row,
  re-reading the child's `pi.live` and `pi.usage` at most once a second; not a watch per child (`TREE` R9).
- **The child page** (`P70` P8, P9): the "Subagent of <parent>" crumb, the role chip and the ceiling line in Rust's
  words, **Stop** while live, and the read-only composer note until the owner task ends.
- **Approval cards** from a child: "Asked by subagent *<role>*", default scope Once ([D3](#d3-capabilities-and-approvals)).
  The Inbox and the approval notification carry the same line.
- **New conversation sheet:** "New conversation as …" lists reviewed roles with their descriptions. A role chat shows
  its role chip in the header and the ceiling line under it.
- **Settings → Roles:** built-in and user roles, each with state (reviewed, changed since review, unusable: <reason>),
  on/off, Review (the full file, the model, the ceiling in Rust's words) and Open file.
- **Model's view:** a `roles` prompt section lists the reviewed, on roles (`name: description`, at most 20 roles,
  2 KiB), date-granular like `P70` P15 so it does not defeat prompt caching (`README` L482).

### D7. Stored formats and versions

| Format | Version | On another version |
|---|---|---|
| `config/roles.json` `{"version":1,"roles":{"<name>":{"on":bool,"reviewed":{"<digest>":{parsed role}}}}}` | 1 | Refused at boot: "delete the data directory" (as `config/skills.json`, `CORE/skills.rs` L9–L12) |
| Role files (`/files/agents/*.md`) | No version key; the parser is strict ([D1](#d1-agent-roles)) | A key whose meaning changes gets a new name; the old name becomes unknown and the role unusable until edited. No reinterpretation |
| `pidroid.node` new optional fields `role`, `ceiling` | 7-0's version | Optional fields need no bump (`P70` P5) |

## Security

The boundary is unchanged: Rust is the only one, and the runtime, now in `:runtime` (`P4` L380–L406), is untrusted.

| Threat | Holds because |
|---|---|
| Injected child model calls a tool outside its role | Durable offers only enabled tools; the guard blocks every other name, also after `addTools` |
| Injected child model reaches a capability outside its role | Rust denies outside `grants ∩ chain`, without a card |
| Injected parent model widens a child | Role keys only narrow; `tools` is intersected with the parent's; the chain only grows |
| Injected model plants a role for later | Writing `/files/agents` needs `fs:/files:write` (ask, `SPEC` L350), and the file is inert until the user reviews it in Settings |
| Spend runaway through fan-out or long runs | No per-subagent budget by the owner's decision (2026-12-07); the daily cap and Stop are the boundary |
| Card attribution is spoofed | The asker line is advisory and styled so; the grant still equals the card's parameters (`P4` class B) |
| Compromised runtime omits or forges the chain | It gets no more than its runtime-wide grants; a forged digest is unknown and denied. Accepted (`SPEC` L331–L338); closed in Phase 11 |
| Hostile frames in the new host calls (`roles_list`, the `roles` field, Stop, row fields) | Size caps and decoders under class E's `decoders_never_panic` (`P4` L546–L563) |
| Runtime writes `config/roles.json` | Not reachable from the VFS; class G (`P4` L564–L569) gains the case |

## Review focus

1. **The ceiling filter** in the broker: intersection with every `Target` kind (`CORE/broker/grants.rs` L19–L38),
   `net:*:read` against methods and redirect hops, unknown digests failing closed, and the chain stored on the lease.
2. **The role guard vs `addTools`:** a test where `tool_search` or a fake extension's result appends a tool outside the
   role, and the next call to it is blocked.
3. **Crash safety of the tool:** kill between create and submit, and while the child is parked on a card; one child,
   one submission, one card.
4. **Rust's role parser and the review record:** strictness, the name/file match, the digest over the same bytes as the
   text returned.
5. **Stop:** aborts reach the child, cards are withdrawn, and a late answer mints nothing.

## Testing

Each task runs its focused tests (`CLAUDE.md`, testing cadence); the full `scripts/test.sh` and the journeys run at
phase end, after exporting the Flutter and Android `PATH`.

- **Rust:** role parser (table tests, proptest over front matter); `roles.json` version refusal; ceiling intersection
  per capability family; `broker_check` with chains of 0, 1, 2 and 3 digests and unknown ones; asker on cards and
  default Once; class E for `roles_list` and the new fields; class G for `config/roles.json`; class H: a scripted model
  that calls `subagent` 20 times in one round and in a loop starts that many children, and the daily cap still holds.
- **runtime-js (`npm test`, faux provider):** the tool's start, wake, cut answer, error mapping, reuse on rerun;
  `tools` intersection; the guard against `addTools` and nested codemode calls; a child that runs past 20 rounds is
  not cut off (no `maxTurns` on the child) and compacts when its context passes the threshold (faux provider with a small
  context window); depth 1; `usage` not returned.
- **Flutter:** subagent row states, child page Stop and crumb, card asker line, Roles page, the sheet.
- **Journeys** (numbers provisional; they start after 7-0's J52–J53, `P70` P16):

| # | Journey | Checks |
|---|---|---|
| J54 | Delegate to `reviewer` | Row shows role and status; Open shows the child with crumb and ceiling line; the answer returns to the parent |
| J55 | Ceiling denies without a card | The reviewer's write is refused "outside role reviewer"; no card; an audit row |
| J56 | A child's card | `researcher` asks for a `net` origin; the card says "Asked by subagent researcher" with Once selected; Allow; the parent answers |
| J57 | Kill while a child waits on a card | The process is killed with the card open; after restart, one child, one card; Allow completes the run (`lifecycle` suite) |
| J58 | Stop | Stop on the parent aborts the child and withdraws its card; Stop on a second run's child returns "stopped by the user" and the parent continues |
| J59 | Roles in Settings and a role chat | Review a user role; "New conversation as" it; edit the file; it shows "Changed since review" and is not offered |
| J60 | Limits | A scripted model runs a child for more than 20 rounds with no cutoff and the row's turns keep counting, and several children run at once with no cap; a child's own `subagent` call is refused; Stop ends a long child |

## Risks

| # | Risk | Weight | Mitigation |
|---|---|---|---|
| R1 | Ceilings and the guard are advisory against compromised runtime code | Medium (accepted in `SPEC` §7.3) | Narrow-only; unknown digests denied; Phase 11 moves the check to Rust-derived identity |
| R2 | Standing grants (1 hour, Always) minted from a child's card are runtime-wide | Medium | Once is the default on a child's card; the asker line says who asked |
| R3 | Fan-out and long child runs eat the daily cap: with no per-subagent limit, one child can use many of the 300 requests (owner's decision, 2026-12-07) | Medium | Accepted: the daily cap (`SPEC` L744 80% alert), Stop, and the row's turns and tokens |
| R4 | A child's compaction fails (`Compaction failed: …`, `README` L759) and the run ends `unanswered` | Low | The parent gets an error result with the reason; the child can be opened and continued |
| R5 | Review friction: every edit of a user role needs a new review | Low | It is the point; built-ins need none |
| R6 | A role naming a model whose provider was removed fails at use | Low | Clear error result; Settings shows "model not set up" |
| R7 | `discoveryCatalog` (unreleased) would let a child start with only the APIs it needs; building PiDroid's own would duplicate it | Low | Not built; adopt when Durable releases it (re-check before the plan) |
| R8 | The `pi.live` v4 change on upstream `main` alters the retry fields the row reads | Low | Read only `run.turns` and status; re-check on upgrade |
| R9 | Rust's record of reviewed digests grows | Low | Cap 256, oldest unused first; an evicted digest denies its old nodes, which the user can re-review |
| R10 | Many children at once load the phone (memory, the one task-graph watch, rows, cards) | Low | Accepted by the owner's decision; one throttled watch (Q17); Stop; revisit if a journey shows jank |

## Decisions

Each records the question and the decision. "TREE OQ-n" are the shared design's rulings, adopted unless noted.

| # | Question | Decision |
|---|---|---|
| Q1 | Where does a role's ceiling come from: runtime strings or a Rust record? | **Rust's review record, named by digest** ([Approaches](#approaches)). Changes `TREE` F5's "runtime sends the ceiling". |
| Q2 | Must a role be reviewed before use? | **Yes, by hash, as skills.** Built-ins are reviewed by construction. |
| Q3 | Role file location and format? | **`/files/agents/<name>.md`, Pi's keys plus `thinking`, `capabilities`; strict parser in Rust** (`TREE` OQ-7, extended). |
| Q4 | Which built-in roles? | **`general` (default), `reviewer`, `researcher`.** Prompts are the planner's. |
| Q5 | Default subagent role when the model names none? | **`general`**: the parent's tools minus `subagent`, no ceiling of its own. |
| Q6 | Do child cards default to Once? | **Yes**; other scopes stay available (`TREE` F5). |
| Q7 | Does starting a subagent need a card? | **No.** It reaches nothing the parent cannot; the daily cap and Stop bound spend. |
| Q8 | How are `control.addTools` and nested calls kept inside a role? | **A `beforeTool` guard** checking the role's tool list as written at creation. |
| Q9 | Agent-proposed roles (`propose_role`)? | **Deferred.** The agent may write a file (one card); the user reviews it in Settings. |
| Q10 | Per-subagent budget? | **None. Owner decision, 2026-12-07.** The owner asked: "why do subagents need to be limited to 20 turns and 1M tokens? can't we allow them to follow the same lifecycle as the main agent (run for as many turns as needed, and compact when context gets too long)?" and, asked whether a safety net beyond the daily cap and Stop was wanted, answered: "yes, change it; daily cap and Stop are enough". So no `max-turns`, no `max-tokens`, no `afterTools` token guard. A child inherits the parent's agent (no `maxTurns`) and compacts by the harness settings, as the main agent does (`README` L506, L710-L757; `PD/dist/harness/agent.js` L11-L16, L175-L186). The row still shows turns and tokens. |
| Q11 | Fan-out limits? | **None on count; depth 1 only** (`TREE` OQ-6, OQ-16 superseded). Owner decision, 2026-12-07: the 12-per-reply count was dropped with Q10 ("daily cap and Stop are enough"), then "drop the 4-at-once limit too". Depth 1 stays: a subagent cannot start its own, a scope limit and not a spend guard. |
| Q12 | Chain or parallel modes in the tool? | **No**; several calls in one round run in parallel. |
| Q13 | Answer size returned to the parent? | **64 KiB**, with a pointer to the child's conversation. |
| Q14 | Return the child's usage in the tool result? | **No**: it would be counted twice in `harness.usage()`. |
| Q15 | How are a foreground child's failures noticed (`P70` P20, defect 8)? | **Through the parent's row and tool result; no Inbox notice.** `run_failed` keeps refusing unlisted ids. |
| Q16 | Per-conversation Stop (`P70` defect 4)? | **Yes, for every conversation**, plus Stop on the subagent row and child page. |
| Q17 | Live status of children in the parent? | **One task-graph watch, throttled to 1/s**, not a watch per child. |
| Q18 | How is a role applied? | **Once, at creation**; editing the file changes no node (`TREE` F5). |
| Q19 | Foreground parked; background in Phase 9; no UI messaging of a live child | **`TREE` OQ-4, OQ-5, OQ-9 adopted.** |
| Q20 | Version the role file format? | **No version key; strict parser, renamed keys on a meaning change.** `config/roles.json` is version 1. |

### Owner-visible decisions

The owner may want to change these; each is a constant or a small UI choice.

1. **Roles need a review in Settings** before use, and again after every edit (Q2).
2. **Built-in roles** `general`, `reviewer` and `researcher` (Q4).
3. **Limits:** no per-subagent turn or token limit and no per-reply count and no at-once limit (owner, 2026-12-07); only depth 1 stays (Q10, Q11).
4. **A child's approval card starts on Once** (Q6).
5. **A Stop button on every conversation** while it runs (Q16).
6. **The agent cannot propose a role** in this phase (Q9).
7. **A subagent's failure shows in its row and the parent's reply, not in the Inbox** (Q15).

## What Phases 8 and 9 reuse

- **Phase 8 (per-message actions):** the per-conversation **Stop** (D5), so a retry or edit run can be stopped; role
  inheritance on fork: a fork or alternative copies the source node's `role` and `ceiling` into its `pidroid.node` in
  the fork commit, so a fork of a role chat keeps its ceiling (Durable already keeps `pi.agent` as of the entry,
  `README` L506); and the `pidroid.role-guard` selection, which a fork inherits with `pi.agent`.
- **Phase 9 (scheduling):** the **role record and chain** (a schedule's `role` resolves through `roles_list` and its
  digest goes into the occurrence node's `ceiling`); the **limits** (depth 1 applies to each scheduled
  run; a scheduled run follows the main agent's lifecycle too); **child cards' asker line**, extended with `kind: "scheduled"`; the **subagent tool's create-and-submit
  steps**, behind the background anchor and reporter for background subagents (`TREE` Phase 9 item 6); and the
  **notice rule**: background work is the case Q15 leaves open, so Phase 9 extends `run_failed`/`scheduled_run_done`
  to file a notice against the listed top-level ancestor.

## Architecture spec updates

At phase end:
- §7.3: the role ceiling and its chain; deny without a card outside it; child cards' asker line and Once default;
  `config/roles.json` among the trusted-UI-only files (L440); roles' review among the core-only actions (L362).
- §7.4: `config/roles.json`.
- §7.6: per-conversation Stop; the subagent row; Settings → Roles; "New conversation as".
- §10: class E and G cases for `roles_list` and `config/roles.json`.
- §12: "Subagents and plan mode" (L874) becomes "Plan mode". Appendix B row "subagents, plan mode" (L1039): subagents
  done (Phase 7).

## Left to the planner

- The built-in roles' prompts and exact tool lists, checked against PiDroid's tool names.
- Ceiling matching details per `Target` kind (`CORE/broker/grants.rs` L19–L38) and for redirect hops.
- Whether Durable's internal nested tools (`models.*` in code mode, `README` L470) count as role tools; rule: fail
  closed unless the role lists `codemode`.
- The frb surface for Stop, the row and Settings → Roles; the throttle of the task-graph watch.
- Re-check upstream before the plan (`CLAUDE.md`): a Durable release after 1.8.0, `discoveryCatalog`, `pi.live` v4.
