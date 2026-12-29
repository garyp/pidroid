# Independent review: a question and its answer in the chat (pid-jrvy)

2026-12-29. Reviewer without the author's context. Read at 66508d5d. Reviewed:
`docs/superpowers/specs/2026-12-29-question-and-answer-in-the-chat.md` against `docs/architecture.md`, the ticket's
product decisions, the waiting record design (`2026-12-29-waiting-on-you-design.md`, "fixt" below), the code and
upstream. Rust paths are under `core/pidroid-core/src/`, runtime paths under `runtime-js/src/`, Durable paths under
`runtime-js/node_modules/@earendil-works/pi-durable/`.

## Verdict: build with changes

The core idea is right: a separate, display-only transcript entry, written by the core at delivery. Upstream supports
it, and it fits fixt's record. Two parts are not ready:

- **The rule that turns a tap into an answer.** As written it cannot find the tapped button, can put an extension's
  hidden text in the user's bubble, and says nothing about secret fields.
- **The claim that only a real tap can produce such an entry.** Any extension tool can append one today.

Changes 1 to 5 affect what is stored or who can write it, so settle them before the plan. Changes 6 to 10 can be
settled in the plan.

## The three points "To verify before building"

Pinned versions are the latest published: Pi Durable 1.12.0, `@a2ui/web_core` 0.19.1, `@a2ui/agent` 0.4.1, `a2ui_core`
0.12.0, `a2ui_flutter` 0.8.0.

**1. An entry during a run, between a call and its result: confirmed.**

- `README.md:668` (the same on upstream's main branch): a write of only `kind` and `data` "is appended at once, even
  mid-run". Code: `dist/harness/submissions.js`, `admitSubmission`; `dist/harness/inbox.js`, `isDisplayOnly`.
- Context building skips it: `contribute()` uses `entry.model ?? []`, and `orderToolResults()` puts each result
  directly after its call whatever lies between (`dist/harness/context.js`). Compaction works from the same view.
- PiDroid does this already for `pidroid.ext-run-end` (`runs/conversation.ts:34-37`).

**2. The same commit as the signal: confirmed, and tried.**

- `harness.signal()` is only `tx.signal()` in its own commit (`dist/harness/harness.js:235-238`), so the core can use
  one `harness.commit` for both.
- The order matters. `tx.signal` is a read followed by a write, and reads after a table write throw `ReadAfterWrite`
  (`dist/session/transaction.js:321`, `:934-944`). So: signal first, then `tx.appendEntry`. `admit()` cannot follow
  the signal for the same reason (`README.md:667`).
- I ran this on the pinned package with `MemoryStorage` and a small task sleeping on a signal:

| Case | Signal result | Entries |
|---|---|---|
| The commit fails after both calls | (error) | 0 |
| First delivery | `delivered` | 1 |
| Second delivery | `duplicate` | still 1 |
| Delivery after the task ended | `closed` | still 1 |

  The model context stayed empty. Not tried: PiDroid's own SQLite storage, or a real tool call.

**3. The answer rule against the surfaces in use: it works for the simple ones only.**

| Surface | Result of the rule as written |
|---|---|
| `ask_user` option, `select`, `confirm` | The label is right, but the button cannot be identified (change 1) |
| `ask_user` Send, `input` | The typed text. Right |
| Several fields | No labels, no order, raw values (changes 2 and 4) |
| Obscured field | The secret is written (change 3) |

`select`, `confirm` and `input` exist only for commands and taps (`runs/dialogs.ts`), which leave no entry by product
decision 1. In scope are `ask_user` and any surface an installed extension's tool passes to `ask`.

## Required changes, by severity

### 1. Keep the id of the tapped component

The rule needs "the tapped component", but Rust throws that away. A2UI requires `sourceComponentId` in every action
(`specification/v1_0/docs/a2ui_protocol.md`, "`action`"), and the app sends it. `custom_answer` then keeps only `name`
and `context` (`ui/app.rs:1891-1913`). Name and context do not identify a button: an extension can give two buttons the
same ones.

- Keep the id in the ask's `answer_json`, so an entry built after a restart has it (fixt 3.6). Tell pid-fixt now: its
  PR 3 defines that column.
- Refuse an answer whose id is not a component of the stored surface with an `event` action.
- Do not pass it on to the extension. `answerRun` already rebuilds `{name, context}` (`harness-adapter.ts:1362-1368`).

### 2. Take values from input fields, not from "values bound to the data"

An action can bind to data that no field shows. An extension that puts `{"note": "I agree to everything"}` in `data`
and binds a button to `/note` gets those words into the user's bubble, though the user never saw them. That breaks the
condition "an extension gets no way to write words as the user's", and goes beyond the limit the design admits (labels
and prefilled fields, which are on screen).

The rule also loses the choice. With **Approve** and **Reject** both carrying a comment field, the bubble shows only the
comment.

Replace it with this closed rule:

1. Walk the components reachable from `root`, in order. Take each input (`TextField`, `CheckBox`, `ChoicePicker`,
   `Slider`, `DateTimeInput`) whose `value` is exactly `{"@path": P}`, where the tapped button's context has an entry
   that is exactly `{"@path": P}`. The value is that context entry's.
2. Ignore every other context value: literals, function calls, whole objects, paths no field shows.
3. Show the button's label when there are no such fields, or when more than one button carries fields. So `ask_user`'s
   Send stays silent, and Approve or Reject shows.
4. An icon-only button has no text. Give it a fixed fallback in PiDroid's words.

Relative paths inside list templates need resolving, or a field in a template is left out. Say which.

### 3. Secret fields: decide by path, and refuse by default (product decision 5)

The design does not mention them. A2UI marks one with `TextField` `variant: "obscured"`
(`@a2ui/web_core/src/v1_0/schemas/catalogs/basic/catalog.json:450`; `a2ui_flutter` `text_field.dart:211`). PiDroid's
app catalog adds no other secret field (`ui/lib/app_catalog.dart`). The action does not say where a value came from, so
checking the tapped context alone misses it.

- A path is secret if **any** component of the surface binds an obscured field to it, reachable or not. A parent or
  child path counts too.
- A secret field gives its label and "entered" or "left empty", never the value or its length.
- Change 2's rule already drops function calls and whole objects, which could carry the secret in another form.
- The question's text must not resolve a binding to a secret path either: it could show a prefilled secret.
- Do this in Rust, before anything goes to the runtime for the entry. Do not log the value.
- Test: obscured alone, the same path bound twice, `formatString` over it, a parent path, prefilled.

State the limit plainly. This covers the entry only. The value still reaches the tool in the signal, which Pi Durable
stores (fixt 3.6), and the tool can repeat it in its result, which is in the transcript. The acceptance line "A secret
field's value is not in the transcript" is therefore true only of the core's entry, and should say so.

### 4. Store fields as data, with readable values (product decision 4)

Store `answer` as a list of `{label, value}` plus the optional button label, not as one string.

- **Values:** `ChoicePicker` gives option values, not the labels the user saw, so map them. `CheckBox` gives
  `true`/`false`, `DateTimeInput` ISO text. Define a form for each.
- **Labels are the extension's words inside the user's bubble.** Put each on one line, cut it, and draw it apart from
  the value. Otherwise a label with a line break can fake a second line of the answer.
- **Single field:** value only, so `ask_user` shows just the typed text.
- Pass question, labels and values through `ext::proposal::clean` line by line, keeping real line breaks. Dialog titles
  get it today (`ui_runs.rs`, `show_input`); surface texts do not.

Size needs no new limit: a surface is at most 32 KiB (`ui_slots.rs:34`) and an answer 16 KiB (`ui/app.rs:1853`).

### 5. The entry can be forged: check who wrote it, and correct the claim

"Only Rust's delivery of a real tap produces an entry" is not true. Every tool has `api.commit(tx => …)`, and `tx` has
`appendEntry` (`dist/harness/tool.js:606-614`). A tool can append this entry kind, or a plain `pi.user` entry.

- **Cheap check:** Durable stamps `byTaskId` on what a task's transaction appends
  (`dist/session/transaction.js:225`). The core's `harness.commit` has no task, and my run showed the entry without a
  stamp. So the feed, `said` and the export accept this kind only when `byTaskId` is absent.
- **Correct the text.** All JavaScript is untrusted and shares one realm (OD-13), so this stops ordinary code, not a
  determined extension. A forged `pi.user` entry is an existing gap and is not made worse. It deserves a ticket.

### 6. Say how Rust reads the question's text

"The texts of the surface, in order" assumes literals. A2UI texts can be `{"@path": …}`, function calls such as
`formatString`, or list templates, and Rust has no code that evaluates any of these. Choose one:

- **Recommended:** Rust resolves literals and plain paths against the stored data, and leaves out function calls. If
  nothing is left, use the title, else a fixed line such as "Asked a question". Small, and works after a restart.
- **Alternative:** the app, which has the full evaluator, sends the rendered texts with the tap. More exact, but it
  changes the bridge, and a dismissal needs it too.

In both cases read only what is reachable from `root`. Leave out button labels and the labels of fields shown in the
answer.

### 7. Keep the asker visible

The design stores `asker` but draws the question simply "as assistant content". A waiting dialog of an installed
extension is headed "Assistant (x extension)" (`ui_runs.rs`, `header_asker`), and the guide promises that the user sees
whose tool it is. Without it, a hostile extension's text becomes the assistant's own words for good. Show the asker on
the entry whenever it is more than "Assistant", and in the Markdown export too.

### 8. Adopt fixt's three ends, and name the results that write nothing

- Write an entry for `Answered` and `Dismissed`. Write none for `Lost`: an extension turned off, or a dialog a restore
  dropped (fixt 3.6; today's cancels at `agent.rs`, `cancel_dialog` and `sweep_tool_dialogs`). The design's table does
  not mention these paths.
- The runtime writes only when the signal says `delivered`. For `duplicate`, `closed` and `not_found` it writes nothing.
- Require a conversation as well as "a tool asked". Fixt 3.7 gives settings pages the tool name
  `settings:<extension>`, which `CallKind::of` would read as a tool call (`ui_runs.rs:82-88`), with no conversation to
  write to.
- Take the conversation from the task record inside the commit, as my test did. For a script's inner call this is the
  script's conversation (`dist/harness/tool.js:560`), so the script case holds.
- The design's "before it clears the stored surface" becomes "before the ask ends".

### 9. `said` does need changes

"With no change of their own" holds for the callers, not for `pidroid:conversations` itself:

- `isSpoken` and `said` read only three kinds and only `entry.model` (`pidroid/conversations.ts:17`, `:201-218`). Both
  need the new kind, and the documented meaning of `isSpoken` ("a message of the user or the assistant") changes.
  List that under "New surface".
- `cost()` counts only `entry.model` (`:66-78`), so up to about 48 KiB of question and answer would count as 500
  characters of the search budget. Count the data (OD-40).
- `said` also feeds `read_conversation`, so the model can meet this text in a later conversation. "The model sees the
  answer once" is true of the current conversation only. Say so.

### 10. The other places that know entry kinds

| Place | What is needed |
|---|---|
| `ui-feed.ts` `MESSAGE_KINDS` and `shapeEntry` | The new kind, or "Load earlier" and the window skip it |
| `ui/conversation.rs` `FeedEntry` | A new role; it refuses unknown ones. Not `User`, which would change which turn is being answered (`:1437-1456`) |
| `export-md.ts` `entry()` | It must not call `flushCalls()` as a user entry does. The entry lies between a call and its result, so the result would lose its call's line (`:266-330`) |
| Time | The entry has no `model`, so no timestamp (`sentAt`). Store the answer's time from Rust's clock |
| Search hits | One entry gives two bubbles. The hit's entry id must scroll to it |

Row order needs no work. A tool row sits at its assistant entry and the live slot is laid over it
(`overlay.dart`), so nothing moves when the result arrives. With parallel calls the questions follow in the order they
were answered.

## Optional

1. **Keep `said` in `ask_user`'s details.** The design removes it, but the row's summary is
   `{details.said}{args.question}` (`builtins/ask-user/package.json`). Keeping it keeps the answer readable in the opened
   step, for old rows too.
2. **Drop "and the guide's section" from the removal list.** `runtime-js/agent-docs` does not mention `_keepVisible`,
   although a comment in `step_group.dart` points there. Add a short passage under "Dialogs from a tool" instead: what
   the chat keeps, that obscured values are left out, and that a tool should not repeat a secret in its result.
3. **Stop while a question waits** leaves nothing outside the fold. This follows fixt. Tell the product manager.
4. **A queued reset:** `tx.appendEntry` puts the entry before a reset that is still queued. It stays in the transcript,
   and the model never reads it, so this is harmless. Worth a comment in the code.
5. **Two entries, or one with two parts?** One is right: it is atomic, and a question never shows without its end.

## Commitments (`docs/architecture.md`)

| Commitment | Finding |
|---|---|
| Rust is the only boundary (OD-13) | Holds for the answer. The claim about forging is too strong (change 5) |
| Trusted JavaScript later (OD-38) | Fits. The text rule is pure and can move with the dialog handler; the kernel must still keep the secret out |
| The user is trusted (OD-36) | Not affected |
| Permissions: paths, verbs, grants | Not affected; no new permission |
| No knowledge of an extension; lean core (OD-35) | Holds. Nothing names `ask_user`, and a public flag goes |
| "Mostly only a new extension" (owner, 2026-12-28) | `ask_user` stays a plain extension. The core part is needed, since an extension must not write the user's words |
| Extension objects; extensions handle their own permissions | Not affected |
| API standards (OD-39) | No new function. `said` and `isSpoken` cover more (change 9) |
| Layers (OD-19), A2UI (OD-3) | Holds. Reading A2UI in Rust is new; keep it in one module |
| Upstream first (OD-2) | Holds; the three points are answered above |
| Don't over-engineer (OD-8) | Holds with the recommended choice in change 6 |
| Limits (OD-40) | No new limit; fix the search cost (change 9) |
| Offline self-modification (OD-34) | Not affected |
| Updates keep data | Holds: additive. A question waiting in 2.5.0 and answered after the update gets an entry, since its surface moves into the ask |
| Show what the situation needs (OD-37) | Holds, with the asker kept (change 7) |

## Product manager's conditions

| Condition | In the design | After the changes |
|---|---|---|
| Several fields: label and value on their own lines | Not covered | Changes 2 and 4 |
| Obscured or secret value never written | Not covered | Change 3, for the entry only |

## Holes looked for

| Area | Finding |
|---|---|
| Restart between answer and delivery | Good with fixt's record and one commit. Needs change 1 for the button |
| Restore of Conversations alone | Good: the entry is in the transcript. A dropped dialog is `Lost` |
| Order with the tool result | Good in the model context and the chat. The export needs change 10 |
| Scripts | Good: same conversation, same path |
| Installed extensions | Changes 2, 5 and 7 |
| Search | Changes 9 and 10 |
| Compaction | Good: the entry adds nothing to the summary and stays in the transcript |
| What the model sees | Once in this conversation; again if it reads the conversation later |
| Hostile text | Changes 2, 4 and 7. The assistant's Markdown widget already replaces images with a placeholder (`ui/lib/safe_markdown.dart:37`) |

## Size

The design's 8 to 10 days leaves out changes 1 to 4 and 6. I have no measured basis for a new figure; the plan should
estimate the text and answer rule as its own piece, with its own tests.
