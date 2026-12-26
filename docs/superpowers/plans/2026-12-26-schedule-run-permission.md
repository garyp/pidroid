# A separate permission for scheduled agent runs (pid-b9p5)

**Goal:** a lasting permission given for a reminder never lets an agent run be scheduled, with data written by 2.2.0
still opening and a 2.2.0 Deny still refusing both.

**Design.** A schedule request is still declared as `write /schedules/<conversationId>`. Rust derives the path grants
are matched against (`Request::target`) from the arguments it validates: with a `prompt`, it is
`/schedules/<conversationId>/run`. The runtime cannot choose it (a request declared on the run path is refused), so
`runtime-js` needs no change to what it declares (owner decision 13). The gate already validates and coerces the
call's arguments before declaring them, so `prompt` in the request is `prompt` in the call.

**Matching.**
- An allow grant of a schedule covers exactly its path. A grant on `/schedules/<c>`, including one stored by 2.2.0
  by prefix, covers reminders only. A Once lease is minted on its request's target, so it needs no exception. An
  agent-run call approved once but not yet run when the app is updated asks again.
- Deny and ask grants stay at the family root `/schedules/<c>` by prefix, so they cover both.
- No stored format changes: stored requests keep their path, and grants use the existing columns.

**Decisions** (for product review):
1. An Allow on an agent-run card covers agent runs only, not reminders. Each card's answer covers its own kind.
2. A Deny on either card covers both kinds (deny grants sit at the family root, as everywhere).
3. A 2.2.0 lasting Allow covers reminders only, so the first agent run after the update asks.
4. A schedule with a `prompt` is an agent run whatever else it has (`message`, `start: on_open`).
5. Card line: "schedule a reminder for later in this conversation" or "schedule an AI run for later in this
   conversation, which may cost money", with a note under a lasting scope. Settings: "Schedule reminders for later",
   "Schedule AI runs for later, which may cost money", and "Schedule reminders and AI runs for later" (deny, ask).

**Files.** `broker/path.rs` (run path), `broker/request.rs` (target), `broker/grants.rs` (exact allow),
`broker/approvals.rs` (mint the target exactly), `broker/card.rs` and `ui/inbox.rs` (copy),
`builtins/schedule/tools.ts` (tool description), the conversation-tree and architecture specs, known limits.

**Tests** (first, failing): `core/pidroid-core/tests/conversation_grants.rs` and `tests/broker.rs`.
