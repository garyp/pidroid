# A separate permission for scheduled agent runs (pid-b9p5)

**Goal:** a lasting permission given for a reminder never lets an agent run be scheduled, and a lasting Deny of agent
runs leaves reminders alone, with data written by 2.2.0 still opening and a 2.2.0 Deny still refusing both.

**Design.** A schedule request is still declared as `write /schedules/<conversationId>`. Rust derives the path grants
are matched against (`Request::target`) from the arguments it validates: with a `prompt`, it is
`/schedules/<conversationId>/run`. The runtime cannot choose it (a request declared on the run path is refused), so
`runtime-js` needs no change to what it declares. The arguments are the ones the runtime reports, and the schedule task
is created in JavaScript, so the split holds against a misled model, not against hostile extension code. The gate already validates and coerces the
call's arguments before declaring them, so `prompt` in the request is `prompt` in the call.

**Matching.**
- An allow grant of a schedule covers exactly its path. A grant on `/schedules/<c>`, including one stored by 2.2.0
  by prefix, covers reminders only. A Once lease is minted on its request's target, so it needs no exception. An
  agent-run call approved once but not yet run when the app is updated asks again.
- A Deny answered on a reminder card, a 2.2.0 Deny and every ask grant sit at the family root `/schedules/<c>` by
  prefix, so they cover both. A Deny answered on an agent-run card is stored on `/schedules/<c>/run`, which does not
  cover `/schedules/<c>`, so reminders are unaffected.
- No stored format changes: stored requests keep their path, and grants use the existing columns.

**Decisions** (for product review):
1. An Allow on an agent-run card covers agent runs only, not reminders. Each card's answer covers its own kind.
2. A Deny on a reminder card covers both kinds; a Deny on an agent-run card blocks AI runs only.
3. A 2.2.0 lasting Allow covers reminders only, so the first agent run after the update asks.
4. A schedule with a `prompt` is an agent run whatever else it has (`message`, `start: on_open`).
5. Card line: "schedule a reminder for later in this conversation" or "schedule an AI run for later in this
   conversation, which may cost money", with a note under a lasting scope. Settings: "Schedule reminders for later",
   "Schedule AI runs for later, which may cost money" (allow, or a deny of runs), and "Schedule reminders and AI runs
   for later" (a deny or ask of both).

**Files.** `broker/path.rs` (run path), `broker/request.rs` (target), `broker/grants.rs` (exact allow, a deny on the run path),
`broker/approvals.rs` (mint the target exactly, deny on it), `broker/card.rs` and `ui/inbox.rs` (copy),
`builtins/schedule/tools.ts` (tool description), the conversation-tree and architecture specs, known limits.

**Tests** (first, failing): `core/pidroid-core/tests/conversation_grants.rs` and `tests/broker.rs`.
