# A question and its answer in the chat, from the core's ask primitive

Software architect, 2026-12-29. Design for 2.6.0, proposed as part of pid-fixt. No code. It replaces
`details._keepVisible`. I wrote it, so a fresh reviewer checks it against `docs/architecture.md` before building.
Read from main (39ea0d0a) and Pi Durable 1.12.0's types; nothing was run.

## The owner's words and the product look

Owner, 2026-12-29, on `details._keepVisible`: "It feels a bit hacky. Is there no cleaner way for the ask_user tool
to accomplish this? Maybe the user's answer should be a separate entry from the tool?"

Product manager's look:

- The question sits outside the fold, in the assistant's place.
- The user's answer is their own bubble under it, and never folds.
- A dismissed question leaves one small centred line.
- The tool call itself folds like any step.
- Search finds the question as the assistant's text and the answer as the user's.

Conditions: it works for any extension's question, also one asked from a script; nothing names `ask_user`; the model
sees the answer once; an extension gets no way to write words as the user's.

**The look can be done.** The owner's suggestion is the design: the answer is a separate entry. The core writes it,
not the tool.

## How it works today (checked)

- A tool asks with `ask(surface, …)` from `pidroid:ui`. That calls the host function `ui_custom_show`, and Rust
  stores the surface in the call's row in `policy.db` while the call sleeps (`ui_runs.rs`, `show_input`).
- The app shows the stored surface in place of the composer (`UiCustomInput`, with `asker` and `from_tool`).
- The user's tap goes to Rust (`App::answer_custom_input`). Rust checks that this is the dialog the conversation
  shows, then has the runtime deliver the action as a Durable signal (`runs/lifecycle.ts` `answerRun`), and clears
  the stored surface (`clear_input`).
- **So after the answer nothing is left for the feed.** The surface is deleted, and the action lives only in the
  signal the tool reads. The feed carries only "this call is waiting" (`read_asking_tasks`). This is what I had not
  verified, and it means even "keep the call in view" needs a new record.

## The design

One point in the core sees both the question that was shown and what the user did: Rust, when it delivers the
answer. Everything hangs on that point.

1. **Rust makes the exchange.** At `answer_custom_input`, for a question a tool asked (`from_tool`), before it
   clears the stored surface, Rust builds:
   - `asker`: as the header already has it;
   - `question`: the texts of the surface, in order, without button labels (and the title, if any);
   - `answer`: what the user did, by one general rule. If the tapped component's action carries values bound to
     the surface's data (what the user typed or picked), the answer is those values. Otherwise it is the label of
     the tapped button. A dismissal has no answer.
   For `ask_user` this gives the option's text for a tap on an option, and the typed text for Send, with no
   knowledge of `ask_user`.
2. **The core runtime writes one transcript entry**, in the same step that delivers the signal. It is a
   display-only entry: Pi Durable's `EntryRecord` allows an entry with `data` and no `model` messages ("absent for
   display or bookkeeping entries", `dist/types.d.ts`). So the model never reads it and sees the answer once, in the
   tool's result. This is core code (`runs/`), not an extension, and no public API is added.
3. **The feed and the app draw it** as the look says: the question as assistant content, the answer as a user
   bubble, a dismissal as one small centred line. They are not tool rows, so the fold never takes them. The tool
   call's own row is an ordinary step and folds.
4. **While the question waits,** nothing changes: it shows in place of the composer, and the run is marked waiting.
5. **`details._keepVisible` is removed:** the fold rule in the app, the pass-through in `ui-feed.ts`, the flag and
   `said` in `ask_user`, and the guide's section.

### Each condition

| Condition | How |
|---|---|
| Any extension's question | The entry comes from `ask`'s own delivery path. Every tool's question passes through it. |
| Asked from a script | The script's inner call asks through the same path, and the entry is written into the conversation's transcript, not into the script's row. Today's flag cannot do this. |
| Nothing names `ask_user` | Rust reads the surface and the action. The answer rule is general. |
| The model sees the answer once | The entry has no model messages. |
| No way to write words as the user's | Only Rust's delivery of a real tap produces an entry, and its text is taken from what was on screen and what the user entered. No function is given to extensions. One limit to know: an extension chooses its button labels and can fill a field in advance, so the bubble shows what the user tapped or sent, which is text they saw. |
| Restart, replay | It is a transcript entry, so it is there after a restart. The tool runs again after the answer, but the entry is written at delivery, not by the tool, so a rerun writes nothing. Delivery must write it once: Durable already answers `duplicate` for a second delivery. |
| Search and `said` | `said(entry)` gives the question as the assistant's words and the answer as the user's, so the Chats search and the past-conversations extension find both with no change of their own. |
| Backup, export | Conversations are backed up and exported from the transcript, so it comes along. A record kept in `policy.db` would not: Permissions are a separate part of a backup. That is why the entry lives in the transcript. |

### Why not the other ways

- **A flag in the result (today), or a declared property of the tool:** the tool decides what the app shows, any
  extension can pin any call, and neither works from a script.
- **An API for extensions to add entries:** new public surface, and it lets an extension write the user's words.
- **Only a record in Rust's own store, laid over the call's row:** enough to keep a call in view, but search, backup
  and export would each need their own extra path.

### Commitments (`docs/architecture.md`)

- The core knows no extension, and the core stays lean (OD-35): one small addition to the ask primitive, one public
  flag removed, no extension named.
- Show what the situation needs (OD-37): what involved the user is content; the call is detail.
- Upstream first: uses Pi Durable's display-only entries; nothing custom in storage.
- Trust: the text comes from Rust. The entry is stored by the runtime, as every user message already is.
- Nearest existing mechanism: the "waiting on you" record that pid-fixt unifies. This extends its end: when a
  question is answered or dismissed, the record leaves an entry behind instead of only being cleared. Approvals
  already leave their trace in the call's own row and are not changed here.

### New surface (for the PR and for the owner)

- A new transcript entry kind for an answered or dismissed question (stored format: additive; 2.5.0 data needs no
  migration).
- A new item kind from the feed to the app.
- `said` returns two more items for such an entry.
- Removed: `details._keepVisible`.

### To verify before building (upstream first)

1. That Pi Durable accepts an entry appended to a conversation while its run is under way, between a tool call and
   its result, and that context building skips an entry without `model`. Read the upstream source and an example;
   cite it in the plan.
2. That the entry can be written in the same commit as the signal, or else that writing it is keyed so a retry
   after a crash between the two writes it once.
3. The answer rule against the surfaces in use: `ask_user`, and the dialogs built on `custom` (`select`, `confirm`,
   `input`). Also what a surface with several fields gives.

### Decisions left to the Product manager

- Whether dialogs of commands and taps (not asked by the assistant) also leave an entry. This design covers
  questions from tools only; the same path would serve the others.
- The question's look after the answer: plain text, or the surface drawn again, disabled. Plain text is what search
  matches, and smaller.
- Questions answered before the update have no entry. They fold with their steps and show when opened. Nothing is
  lost. Honouring the old flag for stored rows is possible but keeps the code we are removing.

## Size

| Version | What | Rough size |
|---|---|---|
| Keep the call in view only | Rust keeps "answered" for the call; the feed carries it; the app's fold rule uses it; the flag goes. The answer still reads as a tool row. No change to search. | 3 to 4 days |
| The full look | The above, plus the text rule in Rust, the transcript entry, `said`, the new rows in the app, export, tests and the question journeys. | 8 to 10 days |

The full look costs about two and a half times as much. The extra buys the answer as the user's own bubble, search
finding it, and questions from scripts handled the same way. I recommend the full look: the smaller version keeps a
tool row standing in for the user's words, which is the part the owner found hacky.

These sizes are estimates from reading, not from a plan.

## Ticket text

**Title:** A question and its answer show in the chat as the assistant's and the user's words (part of pid-fixt)

**Body:** Owner, 2026-12-29: "It feels a bit hacky. Is there no cleaner way for the ask_user tool to accomplish
this? Maybe the user's answer should be a separate entry from the tool?" Replace `details._keepVisible`. When the
core delivers the user's answer to a tool's question (or its dismissal), it writes one display-only transcript
entry holding the question and the answer, with text taken by Rust from the surface shown and the user's action.
Design: `docs/superpowers/specs/` copy of `pid-fixt-question-and-answer-in-the-chat.md`. New surface: see the
design; the architect answers on the PR.

**Acceptance:**
- An answered question shows as the assistant's text with the user's answer as their own bubble under it; neither
  folds; the tool call folds like any step.
- A dismissed question leaves one small centred line.
- The same for a question asked by an installed extension's tool and for one asked from a script.
- Search in Chats and `search_conversations` find the question and the answer.
- The model receives the answer once, in the tool's result.
- After a restart, and after a restore of Conversations alone, the question and answer are still shown.
- No code names `ask_user`; `details._keepVisible` is gone from the app, the runtime, `ask_user` and the guide.
- The three points under "To verify before building" are answered in the plan, with upstream citations.
