# One Notifier Implementation Plan (pid-fixt, PR 1)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Approvals and dialogs reach the phone's shade through one core call and one Android notifier, with no change the user can see.

**Architecture:** Rust writes every word and decides every action of a notification (`Alert`) and hands the whole list to `Platform::asks`. JNI passes it as a JSON array to `HostBridge.showAsks`. `AskNotifier.kt` draws the list and keeps one table, from channel id to how the channel looks. The stores, the Inbox lists and the answer calls stay as they are.

**Tech Stack:** Rust, JNI, Kotlin with `NotificationCompat` (androidx.core 1.20.0), Robolectric, Flutter integration tests.

**Spec:** `docs/superpowers/specs/2026-12-29-waiting-on-you-design.md`, sections 5.2 to 5.5, 11 (PR 1) and 12.

## Global Constraints

- No user-visible change: titles, texts, actions, lock screen versions, routes and tags are today's. The one difference is the dialogs' delay of up to 250 ms (5.5).
- Channel ids and names stay: `approvals` "Approvals", `questions` "Questions", both `IMPORTANCE_HIGH`. No `reviews` channel yet (PR 2).
- `ApprovalReceiver`, `ApprovalAction`, the intent extras' names and the unlock rule do not change.
- At most 5 approvals (oldest) and one summary, at most 5 dialogs (newest).
- `Platform::asks` is called with the Inbox lock held: Kotlin only stores the list and returns.
- An unreadable dialog table still empties the questions. Keeping the last list is section 5.1, PR 4.
- Upstream, read 2026-12-29 (developer.android.com, build-notification): an update posts again under the same id; Android may drop updates that come faster than about one a second; `VISIBILITY_PRIVATE` takes a `setPublicVersion`; creating an existing channel does nothing.

## Decisions

- **"Changed" compares whole alerts, not only tags.** The summary's tag stays `approvals-more` while its count changes, so tags alone would leave a stale number in the shade.
- **`BigTextStyle` goes on alerts with actions.** Those are today's approval alerts; whoever answers from the shade must be able to read the whole sentence. The others stay one line.

## Review Focus

- The number of approvals past five changes: the summary's number follows, silently.
- An approval and a dialog wait at once: answering one leaves the other's notification alone.
- A notification swiped away comes back silently after the next change, and the summary alerts again only after it had gone.
- A missing `publicTitle` (JSON `null`) must not become the text "null" on the lock screen.
- The agent stops while something waits: every notification of both channels goes.

---

### Task 1: The journey `question_from_notification`

**Files:** Modify `ui/integration_test/app_test.dart`, `ui/integration_test/shards.txt`, `docs/testing/user-journeys.md` (J69).

- [ ] Write the journey: another conversation is shown, the driver runs `home ; sleep 1 ; shade ; tap Assistant has a question`, the question's conversation shows, `green` is tapped, the answer holds `The user answered: green`.
- [ ] Run it before any other change: `UI_ONLY=set_key_boots,question_from_notification scripts/emulator-selftest.sh ui`. Expected: `SELFTEST DONE passed=2 failed=0`.
- [ ] Commit.

### Task 2: `Alert` and `Platform::asks`

**Files:** Modify `core/pidroid-core/src/waker.rs`, `ui/inbox.rs`, `ui/mod.rs`, `ui/app.rs`, `app.rs`, `jni/bridge.rs`. Test: `ui/inbox.rs`, `tests/ui_inbox.rs`.

**Interfaces:**
- Produces: `waker::Alert { tag, channel, title, text, public_title, public, route, actions }` (design 5.2; `Clone, Debug, PartialEq, Eq, Serialize`, camelCase); `Platform::asks(&self, alerts: &[Alert])`; `ui::inbox::alerts(pending: &[PendingApproval], questions: &[UiQuestion]) -> Vec<Alert>`; `RecordingPlatform.asks: Mutex<Vec<Vec<Alert>>>`; JNI `showAsks(json)`, a JSON array of alerts.

- [ ] Port the `notification_json_*` tests in `ui/inbox.rs` to `alerts`, with the exact JSON, and add: the summary's words for 1 and 7 more; a dialog's alert (tag `<run>:<n>`, route `chat:<id>`, `Assistant has a question`, `Open PiDroid to answer.`, no public title, no word of the dialog); the newest five dialogs after the approvals.
- [ ] In `tests/ui_inbox.rs`: `platform_gets_approvals` reads the tags of `asks`; new `platform_gets_dialogs` (asked, answered, gone) and `platform_gets_the_new_count` (a seventh approval changes only the summary's title and is told).
- [ ] Run, expect a compile failure; implement; run, expect a pass.
- [ ] Commit with Task 3: without Kotlin's `showAsks` the app would post nothing.

### Task 3: `AskNotifier.kt`

**Files:** Create `ui/android/app/src/main/java/app/pidroid/notify/AskNotifier.kt` and `src/testRobolectric/.../AskNotifierTest.kt`. Delete `ApprovalNotifier.kt`, `QuestionNotifier.kt` and their tests. Modify `HostBridge.kt`, `Core.kt`, `ApprovalReceiver.kt`, `SelfTest.kt`, and the comments and docs that name the old classes.

**Interfaces:**
- Consumes: Task 2's JSON array.
- Produces: `AskNotifier.register(ctx)`, `show(ctx, json)`, `post(ctx, json, foreground)`, `cancel(ctx, tag)`, `hasAlerted(tag)`, `answerIntent(ctx, id, allow, site)`, `requestCode(id, allow, site)`, `EXTRA_ID`, `EXTRA_ALLOW`, `EXTRA_SITE` with today's values.

- [ ] Move both test classes' cases to `AskNotifierTest` on the new JSON, and add the Review Focus cases. Changed on purpose (5.5): a tag that has alerted stays silent after it left the list, except the summary's.
- [ ] Run `:app:testDebugUnitTest --tests '*AskNotifierTest'`, expect a compile failure; implement; expect a pass.
- [ ] Commit Tasks 2 and 3.

### Task 4: Check

- [ ] `scripts/pr-checks.sh` on the final commit.
- [ ] On an emulator: `question_from_notification` and the journeys of design section 12, then suite `notify`.
