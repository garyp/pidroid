# Question and Answer in the Chat Implementation Plan (pid-jrvy)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A question a tool asked and the user's answer show in the chat as the assistant's words and the user's own bubble, and search and export find them there.

**Architecture:** When Rust delivers the end of a dialog, it builds one *exchange* (asker, question, answer, time) from the ask's row alone. The runtime commits it as a display-only transcript entry together with the signal. The feed, `said` and the export read it through one guarded reader, and `details._keepVisible` goes.

**Tech Stack:** Rust (serde_json, jiff), TypeScript on Pi Durable 1.12.0, flutter_rust_bridge, Flutter.

**Spec:** `docs/superpowers/specs/2026-12-29-question-and-answer-in-the-chat.md`, version 2. It governs. The project-files copy (`pid-fixt-question-and-answer-in-the-chat.md`) is the same text but for one line naming its own path, so nothing had to be brought over. Its review: `docs/superpowers/references/2026-12-29-question-and-answer-independent-review.md`. Built on pid-fixt parts 3 and 4 (`asks`, `DialogEnd`, "dialog" for "question").

## Global Constraints

- An entry only for a dialog that a tool asked, that has a conversation, and that ended `Answered` or `Dismissed`. Never for `Lost`, a command or a tap.
- Nothing names `ask_user`. No new function for extensions, no host function, no permission.
- An obscured field's value never leaves Rust for the entry and is never logged: only its label and `entered` or `left empty`.
- Questions answered before the update get no entry. The old flag is not honoured.
- No new limit: a surface is at most 32 KiB, an answer 16 KiB.
- Ships in the same release as pid-fixt part 3: Task 2 changes what `asks.answer_json` holds, which no release has written.

## Commitments (`docs/architecture.md`)

OD-13: the text is Rust's, from the surface and the tap. OD-35: one small addition to the ask, no extension named, one public flag gone. OD-37: what involved the user is content, the call folds. OD-40: the search budget counts the entry. Updates keep data: the entry is additive. Nearest existing mechanism: the ask's end (`end_dialog`), extended; and `pidroid.ext-run-end`, already a display-only entry.

## Upstream, checked 2026-12-30 (`@earendil-works/pi-durable` 1.12.0: pinned and latest)

1. **An entry with only `kind` and `data` is appended at once, also mid-run, and the model never sees it.** `README.md:668`; `dist/harness/inbox.js:99` `isDisplayOnly`; `dist/harness/context.js:212` `contribute` (`entry.model ?? []`) and `:264` `orderToolResults`.
2. **Signal and entry fit one commit, in one order.** `Harness.signal` is only `tx.signal` in a commit (`dist/harness/harness.js`, `signal`). `Tx.signal` is a read that stages a write, and `Tx.appendEntry` a write (`dist/session/transaction.js`); a read after a table write throws `ReadAfterWrite`. So: **`tx.task` (for the conversation), `tx.signal`, `tx.appendEntry`**. The spec says "signal first" and does not place the task read.
3. **A task's own appends carry `byTaskId`;** a `harness.commit` has none (`transaction.js`, `#appendEntry`).

**Tried on PiDroid's SQLite storage with a real tool call** (throwaway, 2026-12-30): `App` with its runtime, a scripted model calling `ask_user`, `answerRun` patched, `harness.db` read after a restart. Same result for a direct call and for one from a `codemode` script:

| Commit | Result | Entries of the kind |
|---|---|---|
| Append, then signal | throws `ReadAfterWrite` | 0 |
| Signal, append, then throw | throws; the signal is not stored either | 0 |
| First delivery | `delivered` | 1 |
| Second delivery | `duplicate` | still 1 |
| After the task ended | `closed` | still 1 |

The entry lay between the call and its result, in the chat's conversation, without `byTaskId`; one the tool appended had it. The model got the answer once and nothing of the entry.

## Decisions the spec leaves open

- **The time is stored with the answer.** `asks` keeps no answer time, and an answer can be delivered days later, at the next start. `answer_json` becomes `{"action": <action or null>, "atMs": <n>}`; the row's column stays, so `policy.db` stays at 20.
- **An answer without a `sourceComponentId` is refused** like one with an unknown id: A2UI requires it and the app always sends it. The id is the component's own, also inside a list template (`a2ui_core` `component_context.dart`, `dispatchAction`).
- **Relative paths count for secrecy.** At the root `pw` is `/pw`. An obscured field with a relative path makes every list template's `path` secret, since it may be drawn in one. Too much is left out, never too little.
- **Only what the input shows is an answer:** a value of another type than the input's, or a `ChoicePicker` value that is not one of its options, is left out. Otherwise hidden data reaches the bubble.
- **A field inside `Tabs` or a `Modal`'s `content` counts only if its value differs from the stored data.** The user may never have opened it, so an untouched one could carry prefilled words. **For the architect:** this narrows spec section 3, rule 1.
- **Dates:** Rust knows no locale, so `2026-12-31`, `14:30` or `2026-12-31 14:30`, a UTC value in the phone's zone. **For the product manager:** the spec says "as the app shows dates"; this form is the one search and export also see.
- **One feed item, not two.** The item draws both parts, so the entry's id is its key and a search hit scrolls to it.
- **The question is drawn as Markdown,** as A2UI's `Text` draws it; labels and values as plain text.
- **Fixed words:** `Asked a question` (no text, no title), `Tapped a button` (icon only), `entered`, `left empty` (also for any empty field), `Yes`/`No`, `You dismissed the question.`

## Two pull requests

1. **Tasks 1 to 3: the core writes the entry.** Nothing visible changes; `_keepVisible` still works. The stored format, the secret rule and the forgery guard get their review alone.
2. **Tasks 4 to 6: the chat, search and export show it, and the flag goes.**

`main` is sound between them: an entry no reader knows is skipped. Both have a "New surface" section, and the architect answers on each before its merge.

**New surface.** PR 1: entry kind `pidroid.exchange` (stored format, additive); `asks.answer_json`'s shape. PR 2: feed role `exchange`, `UiItemKind.exchange` with `UiExchange`; `pidroid:conversations` `isSpoken` and `said` cover the kind; removed: `details._keepVisible`.

## Review Focus

- An obscured field's value in any form: bound twice, a parent path, `formatString`, prefilled, relative, used as another field's label. Task 1.
- A form left partly or wholly empty: `left empty`, not a missing line or an empty bubble. Task 1.
- PiDroid dies between the tap and the delivery: one entry at the next start, with the time of the tap. Task 3.
- Two questions asked in parallel: each answer under its own question. Task 3.
- A long answer or many fields on a narrow phone with large text: wraps, no overflow. Task 5.

---

## PR 1

### Task 1: The exchange, read from a surface

**Files:** Create `core/pidroid-core/src/exchange.rs`; modify `src/lib.rs`, `src/a2ui.rs` (`pointer_segments` becomes `pub(crate)`). Tests in the module.

**Interfaces, produced:**

```rust
#[derive(Serialize)] #[serde(rename_all = "camelCase")]
pub(crate) struct Exchange { asker: String, question: String, answer: Option<Answer>, at_ms: i64 } // None: dismissed, omitted
#[derive(Serialize)]
pub(crate) struct Answer { fields: Vec<Field>, button: Option<String> }
#[derive(Serialize)]
pub(crate) struct Field { label: Option<String>, value: String }

/// `stored`: the ask's `surface_json`; `action`: `{name, context, sourceComponentId}`, `None`: dismissed.
pub(crate) fn read(stored: &Value, action: Option<&Value>, at_ms: i64, tz: &TimeZone) -> Result<Exchange, String>;
/// Whether `id` is a component of `components` with an `event` action.
pub(crate) fn is_button(components: &Value, id: &str) -> bool;
```

`components` and `data` in `stored` are JSON text (`show_input`). The walk follows `children` arrays, `child`, `tabs[].child`, `trigger` and `content`, each id once. It enters no list template, and no Button for the question. The rules are spec sections 3 to 6 and "Decisions" above.

- [ ] **Step 1: Write the failing tests**, one per row (`answer` as `fields | button`):

| Test | Surface and tap | Expected |
|---|---|---|
| `an_option_gives_its_label` | `ask_user`'s surface, `option_1` | question `Which colour?`; none, `green` |
| `send_gives_the_typed_text` | the same, `send`, `" blue "` | `blue` without label, none |
| `several_fields_keep_labels_and_order` | one of each input, one submit button | `label, value` in walk order; `Yes`; option labels joined by `, `; `7`; `2026-12-31 14:30`; none |
| `approve_and_reject_over_one_field_show_which` | two buttons carry `/note` | `note` value, `Reject` |
| `same_name_and_context_are_told_apart` | two buttons alike but for the id | the tapped one's label |
| `unseen_words_are_left_out` | context with a literal, a call, an object, a path without a field, an option value not offered, a value of another type | none of them |
| `an_untouched_field_in_a_tab_or_modal_is_left_out` | prefilled, then the same field edited | absent, then present |
| `secrets_stay_out` | obscured alone; bound twice; unreachable twin; parent and child path; `~1` escapes; relative path in a template; prefilled and shown by a `Text` and by a label | serialized exchange lacks `hunter2`; the field is `Password`, `entered` or `left empty` |
| `an_icon_button_gets_fixed_words` | Button over Icon | `Tapped a button` |
| `the_question_falls_back` | only calls and templates, with a title; without | the title; `Asked a question` |
| `text_is_cleaned_by_line` | bidi override and CRLF in question, label and value | U+FFFD, real line breaks in question and value, the label on one line of at most `MAX_TITLE_CHARS` |
| `a_dismissal_has_no_answer` | `action: None` | `answer` omitted, question kept |
| `a_cycle_ends` | a Column that contains itself | returns |

- [ ] **Step 2:** `cd core && mise exec -- cargo nextest run -p pidroid-core --lib -E 'test(exchange::)'`. Expected: FAIL.
- [ ] **Step 3: Implement.** A secret field always keeps its label, also when it is the only one. Collect secret paths first, over every component, as unescaped segments; a path is secret if either is a prefix of the other. One `resolve(value) -> Option<String>` serves texts and labels and refuses secret paths, so no caller can forget.
- [ ] **Step 4:** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `Read a question and its answer from a dialog's surface (pid-jrvy)`.

### Task 2: The answer keeps its time and names a real button

**Files:** Modify `core/pidroid-core/src/ui_runs.rs` (`answer_input`, `undelivered_inputs`), `src/agent.rs` (`answer_custom_input`, `DialogEnd`). Test: `tests/ui_runs.rs` (`choose`, `answer_stored` and other answers gain an id and the new shape).

**Interfaces, produced:**
- `RunRoutes::answer_input(&self, task_id: &str, n: u32, action: Option<&Value>, at_ms: u64)`, return type unchanged
- `AnsweredInput { action: Option<Value>, at_ms: i64, .. }` in place of `answer`
- `DialogEnd { Answered { action: Value, at_ms: i64 }, Dismissed { at_ms: i64 }, Lost }`; what the run is told does not change

- [ ] **Step 1: Write the failing tests:** `an_answer_from_no_button_is_refused` (no id, an unknown id, a `Text`'s id: `Err`, and the dialog still waits); `the_answer_is_stored_with_its_time` (`answer_json` is `{"action":…,"atMs":…}`, `action` null for a dismissal).
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --features test-hooks --test integration -E 'test(ui_runs::)'`. Expected: the two fail.
- [ ] **Step 3: Implement.** Check with `exchange::is_button` in `answer_custom_input` before storing; the error is `AgentError` invalid, "That button isn't part of the question." The time is `broker.clock().now_ms()`.
- [ ] **Step 4:** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `Keep a dialog answer's time and check its button (pid-jrvy)`.

### Task 3: One commit for the answer and its entry

**Files:** Create `runtime-js/src/runs/exchange.ts`; modify `runs/index.ts`, `runs/lifecycle.ts`, `harness-adapter.ts` (`answerRun`), `core/pidroid-core/src/ui_runs.rs`, `src/agent.rs` (`end_dialog`). Test: `runtime-js/test/ext-run.test.mjs`, `core/pidroid-core/tests/ui_runs.rs`.

**Interfaces, produced:**

```ts
export const EXCHANGE_KIND = "pidroid.exchange";
export type Exchange = { asker: string; question: string; atMs: number;
  answer?: { fields: { label?: string; value: string }[]; button?: string } };
/** The exchange `entry` holds; undefined for another kind, another shape, or an entry with `byTaskId`. */
export function exchangeOf(entry: EntryRecord): Exchange | undefined;
/** The answer as text: `label: value` per field, then the button, one per line; `undefined` for a dismissal. */
export function answerText(x: Exchange): string | undefined;
// lifecycle.ts
answerRun(harness, taskId, n, answer, exchange?: Exchange): Promise<string>;
// harness-adapter.ts, called by Rust
answerRun(taskId, n, action, modelAwaited?, exchange?: Exchange | null): Promise<string>;
```

`RunRoutes::exchange(&self, task_id: &str, n: u32, end: &DialogEnd, tz: &TimeZone) -> Result<Option<Exchange>, PolicyError>`: `None` unless the row's `CallKind` is `Tool`, the ask has a conversation and the end is not `Lost`.

- [ ] **Step 1: Write the failing runtime tests** on `answerRun` with an exchange: `delivered` leaves one entry; `duplicate`, `closed` and `not_found` add none; without an exchange none; `exchangeOf` refuses an entry with `byTaskId` and one of a bad shape.
- [ ] **Step 2: Write the failing Rust tests** (they read `harness.db`):
  - `an_answered_question_leaves_one_entry`, for `ask_user`, the installed `quiz` (asker `Assistant (quiz extension)`) and a script; it lies in the chat's conversation, and `told()` has the answer once and no `pidroid.exchange` text
  - `a_dismissed_question_leaves_an_entry_without_an_answer`
  - `a_stored_answer_leaves_one_entry_at_the_next_start`, `atMs` as stored
  - `parallel_questions_keep_their_answers`
  - `nothing_is_left_by_a_command_a_stop_or_a_turned_off_extension`
  - `a_typed_secret_is_not_in_the_entry`
- [ ] **Step 3:** `cd runtime-js && npm run build && node --test test/ext-run.test.mjs`, then Task 2's command. Expected: the new ones fail.
- [ ] **Step 4: Implement.** In `lifecycle.ts` one `harness.commit`: `tx.task`, `tx.signal`, and on `delivered` `tx.appendEntry(task.conversationId, …)`. `Harness.signal` resumes the scheduler and `commit` does not, so call `harness.resume()` **before** the commit: an error must keep meaning "not stored". `end_dialog` builds the exchange before the call. If it cannot be read, log that without content and deliver without it: the answer matters more than the entry.
- [ ] **Step 5:** both commands. Expected: PASS.
- [ ] **Step 6: Commit** `Write a question and its answer to the transcript (pid-jrvy)`, then `scripts/pr-checks.sh`.

---

## PR 2

### Task 4: `said`, search and the export

**Files:** Modify `runtime-js/src/pidroid/conversations.ts`, `src/ui-feed.ts`, `src/export-md.ts`, `agent-docs/docs/extensions.md` (the `pidroid:conversations` row). Test: `conversation-search.test.mjs`, `past-conversations.test.mjs`, `ui-feed.test.mjs`, `export-md.test.mjs`, `core/pidroid-core/tests/conversation_search.rs`, `tests/backup.rs`.

**Interfaces, produced:** feed entry `{ id, role: "exchange", asker?, question, answer?: { fields, button? }, atMs, truncatedBytes? }`; `asker` only when it is not `Assistant`.

- [ ] **Step 1: Write the failing tests:**
  - `said` gives `[{who: "assistant", text: question}, {who: "user", text: answerText}]`, only the first for a dismissal; `isSpoken` is true; both refuse a forged entry
  - `cost` of an entry with a 30 000-character question is over 30 000
  - a search for a word of the question and one of the answer both hit that entry; `search_conversations` finds both; a hit's `entry_id` passes `App::show_entry`
  - "Load earlier" and the window keep the entry; a forged one is not shaped
  - export of call, exchange, result: the result still sits under its call's line; the question under `## PiDroid` (`*Assistant (quiz extension) asks:*` before it when named), the answer under `## You` with labels escaped, a dismissal as `*You dismissed the question.*`; a forged entry is absent
  - `backup.rs`: an export restored with Conversations alone still has the entry, and search finds it
- [ ] **Step 2:** `node --test test/{conversation-search,past-conversations,ui-feed,export-md}.test.mjs`; `cargo nextest run -p pidroid-core --features test-hooks --test integration -E 'test(conversation_search::) or test(backup::)'`. Expected: the new ones fail.
- [ ] **Step 3: Implement**, all through `exchangeOf`. Add the kind to `MESSAGE_KINDS`. The export must not call `flushCalls()` for it: it holds exchanges, in order, until no call is pending or the next `flushCalls()`, then writes them, so the order reads calls, results, question, answer.
- [ ] **Step 4:** both commands. Expected: PASS.
- [ ] **Step 5: Commit** `Search and export a question and its answer (pid-jrvy)`.

### Task 5: The chat shows it

**Files:** Modify `core/pidroid-core/src/ui/conversation.rs`, `src/ui/api/types.rs`, the generated bridge; create `ui/lib/conversation/exchange_row.dart`; modify `conversation_page.dart`. Test: `conversation.rs`, `ui/test/exchange_row_test.dart`, `ui/test/step_group_test.dart`, `ui/test/open_at_match_test.dart`.

**Interfaces, produced:** `FeedEntry::Exchange`; `UiItemKind::Exchange`; `UiItem.exchange: Option<UiExchange>`; `UiExchange { asker: Option<String>, question: String, answer: Option<UiExchangeAnswer> }`; `UiExchangeAnswer { fields: Vec<UiExchangeField>, button: Option<String> }`; `UiExchangeField { label: Option<String>, value: String }`. Dart `ExchangeRow({required UiExchange exchange})`.

- [ ] **Step 1: Write the failing Rust tests:** the entry makes one item with its id as key and its time; it is no turn (`last_turn` is the prompt before it); `held_bytes` counts all texts; `cap` cuts each and counts what it cut.
- [ ] **Step 2: Write the failing widget tests:** the question at the start side and the answer in a bubble at the end side; the asker shown only when set; each field's label and value on its own line, the label in a smaller style; a label with `\n` stays one line; a dismissal is one centred line under the question; no overflow at 320 px and text scale 2 with 20 fields; steps on either side fold and the exchange does not; a search target on it scrolls to and tints it.
- [ ] **Step 3:** `cargo nextest run -p pidroid-core --lib -E 'test(ui::conversation::)'`; `cd ui && mise exec -- flutter test test/exchange_row_test.dart test/step_group_test.dart test/open_at_match_test.dart`. Expected: FAIL.
- [ ] **Step 4: Implement**, regenerate the bridge (`docs/agent-memory/commits-and-generated-code.md`). `_timed` puts the time under the answer.
- [ ] **Step 5:** both commands. Expected: PASS.
- [ ] **Step 6: Commit** `Show a question and its answer in the chat (pid-jrvy)`.

### Task 6: The flag goes

**Files:** Modify `ui/lib/conversation/step_group.dart`, `runtime-js/src/ui-feed.ts`, `src/builtins/ask-user/index.ts`, `agent-docs/docs/extension-ui.md`, `ui/integration_test/app_test.dart`. Test: `step_group_test.dart`, `step_group_view_test.dart`, `ask-user.test.mjs`, `ui-feed.test.mjs`.

- [ ] **Step 1: Turn the tests round:** a call whose details say `_keepVisible: true` folds; `ask_user`'s details are `{ said: "green · " }`; oversized details leave nothing behind. Expected: FAIL.
- [ ] **Step 2: Remove** both `_keepVisible`/`keepVisible` functions, their uses and comments. `said` stays: the row's summary uses it.
- [ ] **Step 3: Guide,** under "Dialogs from a tool": the chat keeps the question's text and the answer, whichever tool asked; an obscured field shows only that something was entered; the tool still gets the value, so do not repeat a secret in the result.
- [ ] **Step 4: Journey** `question_from_notification`: after the answer, wait for an `ExchangeRow` with the question and `green`.
- [ ] **Step 5:** the four test files pass, and `grep -rn "_keepVisible" ui/lib runtime-js/src runtime-js/agent-docs` finds nothing.
- [ ] **Step 6: Commit** `Remove details._keepVisible (pid-jrvy)`, then `scripts/pr-checks.sh`. On an emulator: `question_from_notification`, since this PR changes what it looks at, and screenshots for the product manager of an option, typed text, several fields, an obscured field, a dismissal, an installed extension's question and one from a script (`docs/agent-memory/acceptance-requests.md`).

## Acceptance criteria

| Criterion | Task |
|---|---|
| Question and answer shown, neither folds, the call folds | 5, 6 |
| A dismissal leaves one small centred line | 5 |
| An installed extension's tool; a script | 3 |
| Search in Chats and `search_conversations` | 4 |
| The model gets the answer once | 3 |
| After a restart; after a restore of Conversations alone | 3; 4 |
| Several fields; obscured fields | 1, 5 |
| An entry written by a tool is not shown, searched or exported | 3, 4 |
| Nothing names `ask_user`; the flag is gone | 6 |
| Upstream cited, one commit tried on SQLite | above |
