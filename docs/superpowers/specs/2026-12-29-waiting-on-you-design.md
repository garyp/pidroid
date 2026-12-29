# One "waiting on you" mechanism (pid-fixt)

2026-12-29, second version, after the software architect's constraints. Design only, for 2.6.0. Read from main at
5fb3dc96. Only the migration's SQL was tried (section 7); nothing else was run. Paths are under
`core/pidroid-core/src/`, `ui/lib/` or `ui/android/app/src/main/java/app/pidroid/` unless they say otherwise.

## 1. What changes

Approvals, dialogs and reviews each have their own way from "stored" to "the user is told" to "the answer arrives".
This design gives them one record with states, one Inbox entry, one notification and one answer path. The user should
notice only one thing: a waiting review (pid-qabj) gets a phone notification.

There stay three kinds, with their own cards and content:

| Kind | Drawn by | An answer |
|---|---|---|
| Approval | The app, from Rust's data | Changes grants, then wakes the call |
| Dialog | An extension (A2UI) | Goes to the extension's code |
| Review | The app, from Rust's snapshot | Applies or drops the snapshot |

In code the shared item is an **ask**. `UiWaiting` is taken: it is a composer message not yet sent
(`UiWaiting` in `ui/api/types.rs`).

**Out of scope:** the publish form and user jobs. They are not cards that wait (owner decision 8).

## 2. The code today

| Step | Approvals | Dialogs | Reviews |
|---|---|---|---|
| "It waits" | `approvals.answer IS NULL` | `ext_runs.input_n IS NOT NULL` | `reviews.state = 'waiting'` |
| "Answered, not carried out" | `answer` set, `delivered = 0` | not stored | `reviews.state = 'applying'` |
| Carried out again after a crash | `undelivered` (`broker/approvals.rs:1236`) | no | `resume` (`review/mod.rs:93`) |
| Answer call | `answer_approval`, `answer_picked_approval` | `answer_custom_input` | `answer_review` |
| Bridged | `UiInbox.approvals` | `UiInbox.questions` | `UiInbox.reviews` |
| "Did it change?" | `App::inbox_lock` | `App::asked` (`app.rs:557-559`) | none |
| Waker call, JSON, JNI | `Platform::approvals`, `notification_json`, `showApprovals` | `Platform::questions`, `question_notification_json`, `showQuestions` | none |
| Android | `ApprovalNotifier.kt` | `QuestionNotifier.kt` | none |

So the same two states are already stored, three times in three forms, and dialogs lack the second one.

Already shared, and kept: `Broker::cancel_task` (`broker/approvals.rs:1691`) ends a task's approvals and dialog in
one transaction for Stop, the start-up sweeps and a turned-off extension; `waitsOnUser`
(`runtime-js/src/ui-feed.ts:940`) and the wake plan (`waker.rs`) know no kind. A review holds no call.

## 3. The record

### 3.1 The table

```sql
CREATE TABLE asks (
    seq INTEGER PRIMARY KEY,     -- the order of asking; a conversation's dialogs queue by it
    id TEXT NOT NULL,            -- approvals.id, "<task>:<n>" for a dialog, reviews.id
    kind TEXT NOT NULL,          -- approval | dialog | review
    state TEXT NOT NULL,         -- waiting | answered
    task_id TEXT,                -- the call or run that asks; NULL: a review
    conversation TEXT,           -- NULL: a settings page, a tapped link, a review started in Settings
    created_ms INTEGER,          -- NULL: a dialog stored by a release that kept no time
    surface_json TEXT,           -- a dialog's surface
    answer_json TEXT,            -- a dialog's answer, from the tap until it is delivered; 'null': dismissed
    UNIQUE (kind, id)
);
CREATE INDEX asks_task ON asks(task_id);
```

An ask is named by its kind and id together, in the table, in every event below and in the answer call. A dialog's id
starts with a task id the untrusted runtime reports, so an id alone could be made to collide with an approval's or a
review's and block that ask.

| State | Approval | Dialog | Review |
|---|---|---|---|
| no row yet | - | - | being prepared, or its card has still to be built |
| `waiting` | no decision | shown, or queued behind another | the card is shown |
| `answered` | decision and grant stored, call not told | action stored, runtime has not taken it | being applied |
| row deleted | call told, or it ended | runtime took it, or its call ended | installed, dismissed, replaced or withdrawn |

A failed apply takes a review from `answered` back to `waiting`.

### 3.2 What stays in the kinds' tables, and why

**The rule: move the fact, never copy it.** Whether something waits or is being carried out is only in `asks`.

| Table | Leaves it | Stays, and why |
|---|---|---|
| `approvals` | `delivered`; the index `approvals_pending` | The request, the pin, the picker, `answer`, `scope`, `input_digest`. They outlive the wait: a rerun of the call finds its deny or its pick there (`plan_request`, `broker/approvals.rs:726-775`), once leases are found through the row (`:262`), and the call stays bound to its input (`broker/input.rs:78`) |
| `ext_runs` | `input_n`, `input_json`, `input_seq` | The run and its route token. A run lives before, between and after its dialogs. A dialog has no life of its own, so its surface moves whole |
| `reviews` | `state` | The snapshot's identity, card, base, stamp, reason, attempts, and a new `preparing` flag, since a proposal being prepared asks nothing yet. The Rust `State` enum stays and is read by a join |

One overlap is left: `approvals.answer IS NULL` still means "no decision", and holds exactly while the ask waits.
`answer` is written in five places today (`broker/approvals.rs:1026`, `:1102`, `:1714`; `broker/input.rs:95`;
`broker/mod.rs:1191`). The three that cancel become one function that also ends the ask, and a debug assertion after
each checks that the two agree.

### 3.3 The module

`asks/` is one module, and only it writes SQL for `asks`. Events go in, row changes come out:

```rust
pub(crate) enum Event<'a> {
    Asked(New<'a>),                                   // a waiting dialog shown again keeps its place and time
    Answered { kind: Kind, id: &'a str, answer: Option<&'a str> }, // waiting -> answered
    Reopened { kind: Kind, id: &'a str },             // answered -> waiting
    Ended { kind: Kind, id: &'a str },
    TaskEnded { task: &'a str },
}
fn decide(rows: &[Ask], event: &Event<'_>) -> Result<Vec<Change>, Refusal>;          // pure
pub(crate) fn apply(tx: &Transaction<'_>, event: &Event<'_>) -> Result<Vec<Change>, PolicyError>;
```

`apply` reads the rows, calls `decide`, writes the changes in the caller's transaction and returns them.

### 3.4 The transactions

Each is one transaction, as its first half is today:

| What happens | Kind's rows | Ask |
|---|---|---|
| A call needs approval | `insert_approval` (`broker/approvals.rs:291`) | `Asked` |
| A dialog is shown | none | `Asked` |
| A review's card is ready | `review::ready`; the replaced review's row goes | `Ended` for the replaced, `Asked` |
| The user answers an approval | `approvals.answer`, the grant | `Answered` |
| The user answers or dismisses a dialog | none | `Answered`, with the action |
| The user says yes to a review | `attempts` | `Answered` |
| The user dismisses a review | row deleted, note for the conversation | `Ended` |
| It was carried out | kind's own | `Ended` |
| A review failed | `reason`, `retry`, `blocked` | `Reopened`, or `Ended` if a newer one waits |
| Call ended, Stop, extension off | approvals cancelled, leases used up, `ext_runs` row deleted | `TaskEnded` |
| Its input changed, or its host call was aborted | approval cancelled | `Ended` |

### 3.5 One answer path

One bridged call replaces four, and the notification's action (`jni/mod.rs:604`) goes through the same function:

```rust
pub async fn answer_ask(id: String, answer: UiAnswer) -> Result<(), UiError>;
/// Exactly one is set, and it must be of the ask's kind.
pub struct UiAnswer {
    pub approval: Option<UiApprovalAnswer>,
    pub dialog: Option<UiDialogAnswer>,
    pub review: Option<bool>,
}
```

1. Reopen a suspended agent, as today (`App::slot`).
2. Read the ask. Refuse unless it waits, is of the answer's kind, and is the one shown: for a dialog, the oldest
   waiting in its conversation, as `is_shown` checks now (`ui_runs.rs:465`).
3. The kind's handler checks its own terms and writes its rows; the ask becomes `answered` in the same transaction.
   Approval: `Broker::answer_card` (`:875`). Dialog: its extension is loaded (`agent.rs:3617`). Review: `stand`, then
   `start_apply`, or `dismiss`.
4. The handler carries it out: the approval signal, the dialog signal, or `carry_out`.
5. The ask ends, or reopens.

At start, each ask still `answered` is taken up again: an approval's or dialog's answer is delivered, and a review goes
through `recover`, as `resume` does now, so it is never applied twice. That replaces `undelivered` and
`mark_delivered`, and gives dialogs what approvals have.

- **The handlers are three arms of a `match`,** each calling its kind's module. No trait or registry (OD-8).
- **Refusals keep today's words and codes** per kind (`already_answered`, not showing, gone).
- **No answer is a refusal.** A task that ends deletes its asks: a waiting host call gets `CapabilityRequired`
  (`broker/mod.rs:1034`), a dialog gets a cancel, and a review is never applied.
- **No JavaScript can answer.** No host function reaches `answer_ask`. The signals stay two: an approval's only wakes
  the call and Rust decides again, a dialog's is the answer itself, and calls parked by 2.5.0 sleep on both names.
- **A dialog whose delivery fails:** if the live runtime answers with an error, the ask reopens and the user sees the
  error, as today. (To check while building: that such an error always means the signal was not stored.)
  If the runtime or process died, the next start delivers it.
  Delivering twice is safe: Pi Durable answers `duplicate`. If its extension is not loaded yet, it stays `answered`
  until it is.

### 3.6 The end of a dialog, which pid-jrvy needs

When an answer or a dismissal is delivered, the ask still holds `surface_json` and `answer_json`. It ends only after
the runtime has said `delivered`, `duplicate`, `closed` or `not_found`. So pid-jrvy builds its transcript entry inside
the dialog handler, from the row alone, and also after a restart in between.

Three paths deliver a dialog's end today: the answer (`agent.rs:3604`), a cancel because its extension went
(`agent.rs:5656`), and a cancel at start for a dialog a restore dropped (`agent.rs:5508`). They become one function
with `enum DialogEnd { Answered(Value), Dismissed, Lost }`. `Lost` is not the user's doing: the model is told what it
is told today, and pid-jrvy writes no entry, or the chat would say the user dismissed a question they never saw.
Whether a tool asked, which decides if there is an entry, is in `ext_runs.tool`; that row outlives the ask.

`answer_json` can hold what the user typed, a secret field included. Pi Durable stores the same value with the
signal, so this is a second copy for a short time, not a new place to leak from. The bug report export and a backup
file leave out both JSON columns (a restore drops waiting asks anyway).

### 3.7 Callers without a conversation

`task_id` names the caller and `conversation` is NULL.

| Caller | `task_id` | Shows | Withdrawn |
|---|---|---|---|
| A tapped link | `ui-open:<id>`, as today (`app.rs:147`) | At once, and in the Inbox | By a newer link, as today |
| A settings page (settings pages design 5.2, 2.7.0) | `settings:<id>`, new for each handler run | On the page and in the Inbox | Leaving the page calls `cancel_task`, the same end as Stop. At start, any left over are ended |
| A command's or tap's dialog | Its run's task, with its conversation | In place of the composer, and in the Inbox | Stop |

- `deliver_answer` skips the signal for a caller with no Durable task. Today it tests for `ui-open:`
  (`agent.rs:7385`); it becomes one function that knows both prefixes.
- **One point for the settings pages design:** `onOpen` and a tap end when the page is left, but a handler started by
  `askAddress` does not. If both ran under one task, leaving the page would withdraw the job's card too. So each
  handler run needs a task id of its own; `settings:<extension>` can be its tool name, by which the page finds its
  cards.

pid-fixt builds the record so that these fit. The settings rows come with pid-h045.

## 4. Record or view

The first version of this design kept the three stores and built the Inbox list as a view over them. It refused a
table because each row lives with something else, and because a table adds "a way for the two to disagree".

| | View | Record |
|---|---|---|
| Two sources that can disagree | None added; the two states stay in three forms | None added for dialogs and reviews, since the fact moves. For approvals, `answer IS NULL` overlaps (3.2) |
| A crash between answer and delivery | A dialog is shown again although the runtime may have the answer; a second, different answer is then dropped as `duplicate` and the user is not told (`agent.rs:3626-3636`) | Delivered at the next start, for every kind |
| pid-jrvy | Works if delivery comes before clearing, but an entry cannot be finished after a crash | From the row, any time |
| Answer calls | Three stores to look in, so separate calls are natural | One lookup gives kind, state and whether it is shown |
| Ending a task | Two halves | One statement, plus the approvals' own `cancelled` |
| The 2.7.0 split | `ext_runs` holds a route token and a waiting dialog, so it has two owners | Each table has one owner |
| Cost | No migration; the smaller change | One migration; the code that reads or writes the moved columns in `broker/`, `ui_runs.rs`, `review/store.rs`, `export.rs` and `export/compose.rs` |
| Risk | Low | The approvals' code changes, which decides permissions |

**Recommended: the record.** The view's strongest argument was against a table that copies the fact, and this one
moves it. The view would do for the Inbox and the notifications alone. It does not give one answer path or a dialog
answer that survives a restart, and it leaves the split to separate `ext_runs` later, with a migration of its own.
Doing it now costs no extra migration, because 2.6.0 already has one.

## 5. Inbox, notifications, chat

### 5.1 One list

```rust
/// Something that waits for the user. Exactly one of the last three is set.
pub struct UiAsk {
    pub id: String,
    pub conversation_id: Option<String>,
    pub at_ms: Option<i64>,
    pub approval: Option<UiApproval>,
    pub dialog: Option<UiCustomInput>,
    pub review: Option<UiReview>,
}
```

Three options and not an enum with payloads: flutter_rust_bridge turns such an enum into a `freezed` class, and the
app does not use `freezed` (`ui/pubspec.yaml`). `UiQuestion` goes.

- `UiInbox` becomes `{ asks, notices, skills, source }`. It lists waiting asks, and reviews being applied, whose card
  stays as today. Of a conversation's dialogs, only the one shown.
- Order, cards, spacing and widget keys stay: approvals newest first, dialogs newest first, reviews oldest first.
- The Inbox page has one loop that picks the card by kind. The badge is `asks.length` plus skills and source.
- The chat's `overlay` (`conversation/overlay.dart:100`) takes `asks`. `UiSlots.custom_input` and `asking_tasks` stay,
  now read from `asks`: they work while no agent runs, which the Inbox does not.
- **One behaviour made the same:** today an unreadable approvals table keeps the last Inbox, but an unreadable dialog
  table empties the questions and cancels their notifications (`ui/app.rs:3171`). Any read error keeps the last list.

### 5.2 One waker call

`Platform::asks(&[Alert])` replaces `approvals` and `questions`, on the same terms (`waker.rs:115-124`): under the
Inbox lock, only when the alerts changed, and empty when the agent leaves `Running`. JNI: `showAsks(json)`.

```rust
pub struct Alert {
    pub tag: String,                     // the ask's id; "<id>:<attempt>" for a review
    pub channel: &'static str,           // "approvals" | "questions" | "reviews"
    pub title: String,
    pub text: String,
    pub public_title: Option<String>,    // the lock screen's version
    pub public: bool,                    // all of it may show on the lock screen (only "N more approvals")
    pub route: String,                   // "inbox" | "chat:<id>"
    pub actions: Vec<&'static str>,      // "allow-once" | "allow-site" | "deny"
}
```

### 5.3 The words

The constraint: a notification names the kind and the item, and nothing from the content.

| Kind | At most | Title | Text | Tap | Actions |
|---|---|---|---|---|---|
| Approval | oldest 5, then one summary | `PiDroid asks: <tool>` | the request in Rust's words, as today | Inbox | as today |
| Dialog | newest 5 | `<asker> has a question` | `Open PiDroid to answer.` | its conversation | none |
| Review, waiting | newest 5 | `PiDroid asks for your review` | `Extension plan-notes` | Inbox | none |
| Review, failed | same 5 | `An extension wasn't installed`, or `wasn't updated` for an update | `Open PiDroid to see why: plan-notes` | Inbox | none |

- **Reviews meet it.** The words come from the row's `kind` and `item`, not from the card's title, which the first
  version used. The version, the description and the reason are left out. An extension's name is limited to safe
  characters by the manifest rules.
- **Dialogs meet it already.** The asker is Rust's; the dialog's title and text are never sent (`ui/inbox.rs:689`).
- **Approvals do not meet it today, and I recommend leaving them.** Their text is `PendingApproval.description`
  (`ui/inbox.rs:673`): Rust's sentence for the request, which can name a host or a file path the model chose. It never
  holds the agent's explanation. The reason to keep it is that these notifications carry **Allow once** and **Allow
  site for 1 hour**. Without the sentence the user would allow something they cannot see, against OD-36. The code
  already follows that rule the other way round: where the text cannot say what is asked (a picker, an extension's
  own permission), only Deny is offered (`ui/inbox.rs:666-668`).
  - The lock screen shows only "PiDroid needs your approval", and the actions need an unlock.
  - To meet the constraint to the letter, both Allow actions have to go too. The user would notice, and
    `approval_from_notification` (`ui/integration_test/app_test.dart:3602`), which must pass unchanged, presses Allow
    once.

Other rules:

- **A review has no Install action:** the card must be read first. While it is applied it has no alert. One that
  fails has a new tag, so it alerts again: the user said yes and probably left. "Failed" means tried (`attempts` above
  0) and with a reason.
- "N more approvals waiting" becomes an ordinary alert with its present tag, `approvals-more`.
- Lock screen: a review shows "PiDroid has something for you to review". Dialogs still have no public version.

### 5.4 Limits (OD-40)

All are today's numbers. None was measured, and no resource of the phone is behind them: they protect the user's
attention from a runaway script or an untrusted extension.

| Limit | At the limit |
|---|---|
| 100 waiting approvals (`broker/approvals.rs:30`) | The call is refused with `CapabilityRequired` |
| 8 waiting extension proposals (`ext/store.rs:32`) | The proposal is refused to the assistant |
| Dialogs: one at a time for each call, one shown per conversation | The next waits in the queue |
| 5 notifications per kind | The Inbox lists all |

The limits stay **per kind**, with none on `asks` as a whole. With a shared one, an extension that opens many dialogs
could have approvals refused or push them out of the shade.

### 5.5 One notifier, and channels

`AskNotifier.kt` replaces both notifiers. It draws alerts and knows no kind, except for a table from channel id to
name, description, importance and icon. As both do now, it shows alerts only in the background, cancels those that
left the list, and lets each tag alert once per process. Where they differ today:

| | Approvals | Dialogs | One notifier |
|---|---|---|---|
| Delay before posting | up to 250 ms | none | 250 ms; Android limits fast updates [A2] |
| Tags that have alerted | forgotten when they leave the list | kept | kept, except the summary's |
| Shown already | skipped, summary updated | skipped | skipped if the title is the same, else updated |

`ApprovalReceiver`, `ApprovalAction`, their extras and the unlock rule do not change.

Channels `approvals` and `questions` keep their ids and names, because the user's settings hang on the id and an app
cannot raise a channel's importance later [A1][A3]. Add `reviews`, named "Reviews", at `IMPORTANCE_DEFAULT` (a sound,
no pop-up): a review holds nothing up. No new permission.

### 5.6 Names

"Question" becomes "dialog" in the core (`read_questions`, `lost_questions`, comments, tests). Kept: "has a question",
the channel id, `ask`, `ask_user`, `UiCustomInput`, `ui_custom_show`, and both signal names.

## 6. The trusted side

This is decision code, so in 2.7.0 it goes to the trusted side with its table. Ending a call is the exception
(trusted-side design, section 4.4): the kernel does it in one transaction whether the trusted process is up or not.
So `TaskEnded`, and the sweep at start, are a fixed statement with no decision and no kind's logic in it, and those
writes to `asks` are the kernel's. Delivering at start the asks left `answered` is an effect the kernel starts.

`decide` moves as it is; `apply`'s
write becomes the kernel's commit of the reply's row changes, with the revision check (trusted-side design,
section 4). Proposed owners, for step 1's plan to confirm:

| Table | Written by | Owner after the split |
|---|---|---|
| `asks` | `asks/` | Trusted side; the kernel for ending a call and the sweep at start |
| `approvals`, `grants` | `broker/` | Trusted side |
| `reviews`, `review_notes` | `review/store.rs` | Trusted side; the snapshots' files are the kernel's |
| `ext_runs` | `ui_runs.rs` | Kernel: it says which run a call belongs to, and holds no decision once the dialog has left it |

The trusted side writes the alerts' words and the kernel posts them. The user's tap comes from the kernel. The crate
split waits for this ticket (`2026-12-29-trusted-side-fewer-releases.md`), so all PRs land before 2.6.0 is cut.

## 7. Upgrade from 2.5.0

**One migration.** pid-qabj merged `policy.db` version 19, which no release has shipped (`VERSION` in `policy/schema.rs`).
This change edits the same batch, `SINCE_2_5_0`, and sets the version to **20**. 2.5.0's 18 goes to 20 in one step. A
development database at 19 is then refused with the "Clear storage" error, which `CLAUDE.md` allows between releases;
with the number left at 19 it would open and fail on the missing table. (14 was skipped before.)

| Waiting in 2.5.0 | Becomes |
|---|---|
| An approval with no answer | `waiting` |
| An answer not delivered | `answered`, delivered at the first start |
| A dialog, shown or queued | `waiting`, in the same order, with its surface and time |
| An extension proposal | A review, as pid-qabj has it. Its ask appears when its card is rebuilt at the first start; if its files are damaged it is withdrawn with a notice |
| A skill or own-code proposal | Unchanged; not asks yet |

- **Order for older releases:** `open_schema` runs the permission rewrites for 2.4.0 and earlier after all batches
  (`policy/schema.rs:339-353`), and they cancel approvals using `delivered` (`:440`). They have to run before
  `SINCE_2_5_0`, on 2.5.0's form of the tables.
- **Tried** with Python's SQLite 3.55 on the schema text of 5fb3dc96: a fresh and a migrated database get the same
  schema text, which the restore compares, and the rows above arrive once and in order. The app's bundled SQLite was
  not tried.
- **Restore and backup:** waiting asks are dropped on restore, as approvals, runs and reviews are today
  (`export.rs:1341-1365`). A restore that keeps the device's reviews brings their asks along, without the
  conversation, as it does the reviews (`export/compose.rs`).
- **Channels and posted notifications:** ids, tags, the receiver and routes do not change. Android cancels an app's
  notifications when its package is replaced [A4]; what still waits is posted again with one sound, as today.
- **Alarm, and a user's Stop:** not touched.

## 8. Commitments (`docs/architecture.md`)

| Commitment | How it applies |
|---|---|
| Rust is the boundary (OD-13) | Only Rust delivers an answer, only to the item shown. JavaScript can only ask. |
| Trusted JavaScript later (OD-38) | Section 6. |
| Lean core; no knowledge of an extension (OD-35) | Three pipelines become one. Nothing names `ask_user`. |
| Don't over-engineer (OD-8) | One table and a `match`. No trait, no registry. The two columns only dialogs use save a second table. |
| Separate layers (OD-19) | `Platform` loses one method and all knowledge of kinds. |
| Upstream first | Pi Durable's signals and Android's channels are used as they are. |
| Limits (OD-40) | Section 5.4. |
| Updates keep data | Section 7. |
| Show what the situation needs (OD-37) | Asks are never folded. |
| The user is trusted (OD-36) | A notification offers Allow only where its text says what is allowed. |

**Nearest existing mechanism:** the approvals' pipeline (a stored row, an answer stored before it is delivered,
delivery again at start, `ApprovalNotifier`). It is made general, and the dialogs' copy goes. The agent's own
notifications (`device/DeviceProvider.kt`) are not reused: their words come from the model.

## 9. New surface

- **Stored format:** table `asks`; `reviews.preparing` in place of `reviews.state`; `approvals.delivered` and
  `ext_runs.input_*` removed. `policy.db` version 20.
- **Core mechanism:** the `asks` module and its events.
- **Bridged API:** `UiAsk`, `UiInbox.asks`, `answer_ask` with `UiAnswer`, in place of three lists and four calls.
- **Core to platform:** `Platform::asks` and JNI `showAsks`, in place of two each. **Android:** the channel `reviews`.
- **None:** host functions, `pidroid:*` exports, manifest keys, permissions or grant kinds.

## 10. Lighter alternatives

1. **A third notifier for reviews.** The smallest change; it gives up the ticket.
2. **One notifier only (PRs 1 and 2).** Reviews get their notification. It gives up the record, the one answer path
   and the split's clean owners.
3. **The view (section 4).** One Inbox list with no migration. It gives up the one answer path and delivery after a
   crash.

## 11. Pull requests

1. **One notifier.** `Alert`, `Platform::asks`, `showAsks`, `AskNotifier.kt`, for approvals and dialogs, on today's
   stores.
2. **Review notifications.** The only change the user sees.
3. **The record.** The table, the migration, `asks/`, the answer path, the one dialog end. pid-jrvy can start then.
4. **One Inbox list and the names.**

PR 3 has to be in 2.6.0: once 2.6.0 has shipped version 19, the record needs a second migration, and the split
starts without it. If time runs short, PR 4 can slip. PRs 3 and 4 regenerate the bridge, so nothing else that changes
`ui/api/` should run beside them.

## 12. Tests

**A gap to close first.** The ticket wants the question journeys to pass unchanged, but there are none:
`app_test.dart` never calls `ask_user`, and only `extension_command_dialog` covers a dialog. So PR 1 starts with a new
journey, `question_from_notification`, that passes on main first: the assistant asks, the app goes to the background,
the notification opens the conversation, the answer reaches the model.

**Must pass unchanged:** `approval_inline_allow_once`, `approval_from_notification`, `approval_always_and_revoke`,
`allow_for_this_conversation`, `approved_input_holds`, `extension_fetch_card`, `extension_command_dialog` with
`slot_tap_on_action`, `extension_skill_install`, `ext_provider_lifecycle`, `skill_propose_add`, and the self-test
suite `notify`. Journeys that read `_inbox.approvals` in their own code change that line only. They run before each PR
merges: they are what this change can break. The Rust approval suites (`approvals`, `adversarial_approvals`,
`approved_input`, `picker`) keep their assertions.

**New:**

- `asks`: each event from each state; an answer of the wrong kind, to a queued dialog, or a second one is refused.
- Each kind: the process ends between answer and delivery, and the next start delivers once. A dialog reopens when
  the runtime reports an error. Each `DialogEnd`.
- Migration from 2.5.0 with every row of section 7's table, from 2.4.0 with a cancelled approval, and the
  fresh-against-migrated schema check.
- Alerts: words, route, limit and order per kind; no version, description or reason in a review's; many dialogs leave
  the approvals' alerts in place; none while applying, a new tag after a failure.
- Robolectric: both notifier tests move to `AskNotifierTest`. Flutter: `inbox_test.dart` with all three kinds.
- Journey `review_from_notification` (PR 2).
- By hand, once, before the release: on 2.5.0 leave an approval, a question and an extension proposal waiting and
  change the Approvals channel's sound; update; all three are notified, can be answered, and the sound is kept.

## 13. Open questions

The software architect agreed (2026-12-29) that approval notifications keep the request's sentence (5.3), and that
`ext_runs` is the kernel's after the split.

1. **Should a review pop up on screen, or only make a sound?** Recommended: only a sound. It can be lowered in a later
   release but not raised [A3].
2. **Should skill and own-code proposals notify too?** Recommended: not here. Own-code proposals join when pid-c5au
   makes them reviews.
3. **A review the user has just seen makes a sound when they leave the app.** Approvals do this today. Recommended:
   accept it for both now.

## Sources

Android pages and source read on 2026-12-29.

- [A1] Channels: https://developer.android.com/develop/ui/views/notifications/channels
- [A2] Creating notifications (actions, updates and their rate limit, lock screen):
  https://developer.android.com/develop/ui/views/notifications/build-notification
- [A3] `NotificationManager.createNotificationChannel`: "The importance of an existing channel will only be changed if
  the new importance is lower than the current value and the user has not altered any settings on this channel."
  https://developer.android.com/reference/android/app/NotificationManager
- [A4] AOSP main, `NotificationManagerService.java`, `mPackageIntentReceiver`: on `ACTION_PACKAGE_REMOVED` it cancels
  the package's notifications, also when `EXTRA_REPLACING` is set. Read, not tried on a phone.
  https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/services/core/java/com/android/server/notification/NotificationManagerService.java
