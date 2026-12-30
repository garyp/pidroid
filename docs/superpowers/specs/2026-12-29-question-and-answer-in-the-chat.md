# A question and its answer in the chat, from the core's ask primitive

Software architect, 2026-12-29. Design for 2.6.0, proposed as part of pid-fixt. No code. It replaces
`details._keepVisible`. I wrote it, so a fresh reviewer checks it against `docs/architecture.md` before building.
Read from main (39ea0d0a) and Pi Durable 1.12.0's types; nothing was run by me.

**Version 2, 2026-12-29,** after the independent review
(`docs/superpowers/references/2026-12-29-question-and-answer-independent-review.md`): build with changes. All ten of its
changes are taken. They are in "The design" below, which replaces version 1's, and in "New surface". The reviewer
answered the three upstream points and ran the second on the pinned package.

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
answer. Everything hangs on that point. It builds on the waiting record (`2026-12-29-waiting-on-you-design.md`,
"the ask" below), whose row still holds the surface and the answer when a dialog ends (its section 3.6).

### 1. When an entry is written

- For a dialog that **a tool asked** and that **has a conversation**. Settings pages, commands and taps leave none.
- For the ask's ends `Answered` and `Dismissed`. None for `Lost` (its extension was turned off, or a restore dropped
  the dialog): the user did nothing, so the chat must not say they did.
- Rust builds the exchange before the ask ends. The runtime writes the entry only when the signal's result is
  `delivered`; for `duplicate`, `closed` and `not_found` it writes nothing.
- One `harness.commit` holds both, **the signal first and then `tx.appendEntry`**: a read after a table write throws
  in Pi Durable, and the signal reads. The conversation is taken from the task's record inside that commit, so a
  script's inner call writes into the script's conversation.
- After a restart between the tap and the delivery, the next start delivers from the ask's row and the entry is built
  from the row alone.

### 2. The tapped button

- The ask's `answer_json` keeps the action's `sourceComponentId` beside its name and context (pid-fixt part 3 defines
  the column). Name and context do not identify a button: two buttons can carry the same ones.
- Rust refuses an answer whose id is not a component of the stored surface with an `event` action.
- The id is not passed on to the extension.

### 3. The answer, by one closed rule

1. Walk the components reachable from `root`, in order. Take each input (`TextField`, `CheckBox`, `ChoicePicker`,
   `Slider`, `DateTimeInput`) whose `value` is exactly `{"@path": P}`, where the tapped button's context has an entry
   that is exactly `{"@path": P}`. The value is that context entry's. A prefilled field inside `Tabs` or a `Modal`
   counts only if its value changed.
2. Every other context value is ignored: literals, function calls, whole objects, and paths that no field shows. So
   an extension cannot put words the user never saw into the user's bubble.
3. The button's label is shown when there are no such fields, or when more than one button of the surface carries
   fields (Approve and Reject over one comment field). So `ask_user`'s Send adds nothing, and its options show their
   text.
4. A button with an icon and no text gets a fixed line in PiDroid's words.
5. A field inside a list template is left out; relative paths are not resolved.
6. An answer with no button id is refused like an unknown id (dismissal keeps its own path).

For `ask_user` this gives the option's text for a tap on an option, and the typed text for Send, with no knowledge
of `ask_user`.

### 4. Secret fields

A2UI marks one as a `TextField` with `variant: "obscured"`.

- A path is secret if **any** component of the surface binds an obscured field to it, reachable or not. A parent or
  child of such a path is secret too.
- A secret field gives its label and "entered" or "left empty". Never the value, and never its length.
- The question's text does not resolve a binding to a secret path either, since a field can be filled in advance.
- This is done in Rust before anything goes to the runtime for the entry, and the value is not logged.
- **The limit, stated plainly:** this covers the core's entry only. The value still reaches the tool in the signal,
  which Pi Durable stores, and the tool can repeat it in its result. The guide tells tool authors not to.

### 5. What is stored

One display-only entry (Pi Durable's `EntryRecord` with `data` and no `model`, so the model never reads it and sees
the answer once in this conversation, in the tool's result):

- `asker`, as the dialog's header has it;
- `question`: text lines;
- `answer`: a list of `{label, value}` and the button's label where rule 3 shows it; absent for a dismissal;
- `at`: the time of the answer from Rust's clock, since an entry without `model` has no time of its own.

Values are in a readable form: a `ChoicePicker`'s option labels and not its values, yes or no for a `CheckBox`, a
date and time as `2026-12-31 14:30` (the picked time, in the phone's zone when the user answered). A single field is stored and drawn as the value alone. Question, labels and values go
through `ext::proposal::clean` line by line, keeping real line breaks. A label is one line, cut, and drawn apart
from its value, so a label cannot fake a second line of the answer.

No new limit: a surface is at most 32 KiB and an answer 16 KiB today.

### 6. The question's text

Rust reads the text components reachable from `root`, in order, without button labels and without the labels of
fields shown in the answer. It resolves literals and plain paths against the stored data, and leaves out function
calls and list templates. If nothing is left it uses the dialog's title, else a fixed line ("Asked a question").
Reading A2UI in Rust is new: it lives in one module, used only here.

### 7. Who may write this kind

Every tool can append entries through `api.commit`, so a tool could append one of this kind. Pi Durable stamps
`byTaskId` on what a task's transaction appends, and the core's own commit has no task. So **the feed, `said` and
the export accept this kind only when `byTaskId` is absent**.

This stops ordinary code, not a determined extension: all untrusted JavaScript shares one realm (OD-13). A tool can
also forge a plain user entry today; that gap is older than this design, is not made worse by it, and gets a ticket.

One path is not covered by the check. A tool that calls
`(await api.conversation(api.conversationId, ctx)).submit({ type: "write", entry }, ctx)` appends an entry without
`byTaskId`, so an entry of this kind written that way is accepted. This is the same gap as a forged user entry:
ticket pid-94ud.

### 8. The feed, the app and the export

- The question is drawn in the assistant's place **with its asker** whenever that is more than "Assistant"
  ("Assistant (x extension)"), in the chat and in the Markdown export. Otherwise an extension's text would become
  the assistant's own words for good.
- The answer is the user's bubble, a dismissal one small centred line. They are not tool rows, so the fold never
  takes them. The tool call's row is an ordinary step and folds.
- `ui-feed.ts` (`MESSAGE_KINDS`, `shapeEntry`) learns the kind, or "Load earlier" and the window skip it.
- `ui/conversation.rs` `FeedEntry` gets a new role. Not `User`, which would change which turn is being answered.
- `export-md.ts` must not treat it as a user entry: the entry lies between a call and its result, and flushing the
  calls there would lose the result's line.
- A search hit on the entry scrolls to it, though it draws two bubbles.

### 9. `said` and search

- `isSpoken` and `said` in `pidroid:conversations` learn the kind: the question as the assistant's words and the
  answer as the user's. The documented meaning of `isSpoken` widens, which is listed under "New surface".
- The search cost counts the entry's data, not only `model`, or up to 48 KiB would count as nothing (OD-40).
- `said` also feeds `read_conversation`, so the model can meet this text again when it reads the conversation
  later. "The model sees the answer once" is true of the conversation it is asked in.

### 10. What goes, and what stays

- `details._keepVisible` is removed: the fold rule in the app and the pass-through in `ui-feed.ts`.
- `ask_user` keeps `said` in its details, since its row's summary uses it and old rows have it.
- The guide (`runtime-js/agent-docs`, under dialogs from a tool) gains a short passage: what the chat keeps, that
  obscured values are left out, and that a tool should not repeat a secret in its result.
- While the question waits nothing changes. A Stop while it waits leaves nothing outside the fold, which follows
  the waiting record (the product manager knows).

### Each condition

| Condition | How |
|---|---|
| Any extension's question | The entry comes from `ask`'s own delivery path. Every tool's question passes through it. |
| Asked from a script | The script's inner call asks through the same path, and the entry is written into the conversation's transcript, not into the script's row. Today's flag cannot do this. |
| Nothing names `ask_user` | Rust reads the surface and the action. The answer rule is general. |
| The model sees the answer once | The entry has no model messages. |
| No way to write words as the user's | The core writes the entry at Rust's delivery of a real tap, and its text is taken from fields on screen and the tapped button (sections 3 and 7). No function is given to extensions. Limits to know: an extension chooses its labels and can fill a field in advance, so the bubble shows text the user saw; and a determined extension can forge entries, as it can today (section 7). |
| Restart, replay | It is a transcript entry, so it is there after a restart. The tool runs again after the answer, but the entry is written at delivery, not by the tool, so a rerun writes nothing. Delivery must write it once: Durable already answers `duplicate` for a second delivery. |
| Search and `said` | `said(entry)` gives the question as the assistant's words and the answer as the user's, so the Chats search and the past-conversations extension find both. Their callers do not change; `pidroid:conversations` does (section 9). |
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
  migration). A question waiting in 2.5.0 and answered after the update gets an entry.
- A new role from the feed to the app.
- `pidroid:conversations`: `isSpoken` is true for such an entry and `said` returns its two parts.
- The ask's `answer_json` holds the tapped component's id (defined in pid-fixt part 3).
- Removed: `details._keepVisible`.

### Upstream, answered by the reviewer (cite in the plan)

1. A display-only entry is appended at once, also mid-run (Pi Durable `README.md`, and `admitSubmission`,
   `isDisplayOnly`); context building skips an entry without `model` and keeps each result after its call. PiDroid
   does this already for `pidroid.ext-run-end`.
2. The signal and the entry fit one `harness.commit`, signal first. Run on the pinned package with `MemoryStorage`:
   a failed commit leaves no entry; a first delivery one; a second (`duplicate`) and one after the task ended
   (`closed`) still one. Not tried: PiDroid's SQLite storage, or a real tool call. The plan tries both.
3. The answer rule of version 1 worked for the simple surfaces only; sections 2 to 4 replace it.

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

Version 2 adds the answer and text rules of sections 2 to 6, which these figures leave out; the plan estimates
them as a piece of their own, with their own tests.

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
Design: `docs/superpowers/specs/2026-12-29-question-and-answer-in-the-chat.md`. New surface: see the
design; the architect answers on the PR.

**Acceptance:**
- An answered question shows as the assistant's text with the user's answer as their own bubble under it; neither
  folds; the tool call folds like any step.
- A dismissed question leaves one small centred line.
- The same for a question asked by an installed extension's tool and for one asked from a script.
- Search in Chats and `search_conversations` find the question and the answer.
- The model receives the answer once, in the tool's result.
- After a restart, and after a restore of Conversations alone, the question and answer are still shown.
- Several fields show as label and value, each on its own line. An obscured field's value is not in the entry the
  core writes: only its label and "entered" or "left empty".
- An entry of this kind written by a tool is not shown, searched or exported.
- No code names `ask_user`; `details._keepVisible` is gone from the app and the runtime.
- The plan cites the upstream points and tries the one commit on PiDroid's SQLite storage with a real tool call.
