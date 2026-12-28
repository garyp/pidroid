# Send while a reply runs (pid-97de)

Requirements and acceptance: ticket `pid-97de` (product manager, 2026-12-27). Status: agreed (product rulings and architect's check, 2026-12-27).

## What upstream already gives (pi-durable 1.12.0, the latest, checked 2026-12-27)

README "Busy Conversations" and "Abort and Subagents":

- A message submitted to a busy conversation is stored in the conversation's inbox (`pi.inbox`) by the admission
  commit, and placed when the run answers (`whenBusy: "followUp"`, the default), one per turn, in order.
- `Conversation.abort()` withdraws the queued inputs in the commit that marks the run and returns them.
  `Submission.abort()` withdraws one.
- `admit(tx, draft)` lets the host store its own state in the same commit as the admission.
- With `afterFailedRun: "keep"` (PiDroid's setting), inputs queued behind a failed run stay in the inbox.

`submit` in `harness-adapter.ts` already queues this way. What is missing: the inbox is not shown, the composer hides
Send during its own send, and Stop drops the withdrawn messages.

## Where a waiting message is kept

The message itself stays in Durable's inbox. PiDroid adds one conversation document (`pidroid.composer-sends`),
written in the admission commit: for each composer send, the submission id and the draft as composed (typed text,
attachment paths, skill, prompt template; a returned file is named from its path, and a returned prompt's argument
hint is not kept). Nothing is shown before that commit.

The inbox alone is not enough: its content is the built message (skill block, expanded prompt, attachment lines and
images), and once a message is withdrawn it is gone. `abort()`'s return value lives only in memory, so a killed app
or a discarded runtime would lose it.

The document holds text, names and attachment paths, never file or image bytes. It is bounded: a cap on waiting sends
per conversation and on an entry's size, and a send past either is refused in plain words, leaving it in the composer.
The plan sets the numbers. It is a new stored format, first shipped in 2.5.0, so later changes to it need a
migration. The bug-report export must redact it like the rest of the conversation; the build checks that it does.

The feature is core (it needs the admission commit and the feed), in its own module `runtime-js/src/composer-sends.ts`.

The `composer.pending.<conversation>` and `composer.held.<conversation>` settings keys in policy.db are stored data
first shipped in 2.5.0 too: a later change to them needs a migration.

## What the UI is told

The live feed carries, for the shown conversation, one row per entry of the document whose submission is not placed:

| State | When | Shown as |
|---|---|---|
| `waiting` | in the inbox while a run works | the user's bubble at the end, quietly marked, with Take back |
| `notSent` | in the inbox with no run (the run failed) | "Not sent", with Retry and Take back |
| `returned` | withdrawn, by any path | not a bubble: it goes back to the composer |

Entries whose submission was placed are dropped from the document.

The document is not a second queue: delivery, order and withdrawal are Durable's alone, and Rust and Dart only show
what the feed says. The page is built on the folding change (pid-wqqs): a waiting message is content, so it ends a
run of steps.

## What Stop returns

Stop itself returns nothing new. The composer takes every `returned` row instead, so Stop, Take back, a discarded
runtime, a restart and the other abort paths (outdated runs, Inbox "Stop them") all share one route:

1. Put the rows' drafts, in send order, before the composer's current text; merge attachments.
2. Store the composer draft, with the ids of the entries merged into it.
3. Tell the runtime to forget those entries.

The stored ids make the hand-back idempotent: a `returned` row whose id the draft already holds is not merged again,
only forgotten, so a process death between 2 and 3 neither loses nor doubles a message. A conversation that is not on
screen gets its messages back when it is next opened.

- Take back calls `Submission.abort()`. `already_placed` leaves the message where it is and says it was sent.
- Retry is the existing `retryConversation`, which places the kept inputs first.
- The pending `submit` call of a withdrawn message ends as stopped, not as a failure, so the composer does not also
  restore it.
- A send refused before admission is merged back the same way, also when something new has been typed since.

## Composer

Send stays beside Stop whenever the conversation is busy, including during the composer's own sends; several sends
can be pending. Extension commands run at once, as today, and are not queued. Approvals, questions and run dialogs
behave as today.

## Product rulings (2026-12-27)

1. Returned messages with different skills or prompt templates: the earliest message's stay as chips. A notice says
   what else there was and what to do ("Also had the skill <name>. Add it again if you still want it."), and stays
   until the user sends or dismisses it.
2. More than the attachment limit after a merge: all are kept, Send is refused until enough are removed, and the
   composer says how many are over.
3. Commands run at once during a reply, as today.
4. A message withdrawn while another conversation is shown returns when its conversation is next opened. The list
   shows its usual draft marker there, if it has one.
5. The stored composer draft keeps a sent message until the admission commit has succeeded, so a process death in
   that gap leaves it in the composer (perhaps twice) instead of losing it. The plan picks how the composer learns of
   the admission; if that proves expensive, say why and leave it to pid-u0mi, the ticket for the same loss. If it is
   done here, it closes that half of pid-u0mi.

## Not covered

- Surface actions, extension `sendUserMessage` and scheduled prompts queued in the inbox are not shown or returned;
  Stop treats them as today.
- A message queued by 2.4.0 and still waiting at the update has no document entry, so it behaves as in 2.4.0.

## Tests

Runtime: queue, order, Stop, Take back, failed run, reopen with a waiting and a returned message. Rust: the discard
path. Flutter: composer buttons, merge order, rows. Emulator: the ticket's acceptance list.

## As built

- The sent message is kept until admission by Rust, in `policy.db`'s `settings` (`composer.pending.<id>`), and the ids
  of returned entries the draft holds in `composer.held.<id>`. No schema change; a backup keeps neither.
- The runtime's `submit` is split into `admitSend` and `awaitSend`, so Rust knows when the message is stored.
- Limits: 20 waiting messages per conversation, 256 KiB of typed text each.
- The bug report carries the document with the conversation's other documents, through the same redaction.
