# Review Notifications Implementation Plan (pid-fixt, PR 2)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A review that waits for the user is a notification while PiDroid is in the background, and alerts again when installing it failed.

**Architecture:** Reviews already reach the Inbox through `App::refresh_inbox`, which runs on every change of the extension store and is emptied by `App::clear_inbox` when the agent leaves `Running`. The same pass adds the reviews' `Alert`s to the list it gives `Platform::asks`, so every path that changes a review's card also changes its notification. `AskNotifier.kt` gets one more row in its channel table.

**Tech Stack:** Rust, Kotlin with `NotificationCompat`, Robolectric, Flutter integration tests.

**Spec:** `docs/superpowers/specs/2026-12-29-waiting-on-you-design.md`, sections 5.2 to 5.5, 11 (PR 2) and 12.

## Global Constraints

- Approvals and questions notify exactly as before: their tests keep their assertions.
- Words, tap, limit and lock screen (5.3): waiting `PiDroid asks for your review` / `Extension <name>`; failed `An extension wasn't installed` / `Open PiDroid to see why: <name>`; both open the Inbox, have no action and show `PiDroid has something for you to review` on the lock screen; the newest 5.
- No version, description or reason in an alert. No alert while applying.
- Tag `<id>:<attempts>`. "Failed" is `attempts > 0` with a reason.
- Channel `reviews`, "Reviews", `IMPORTANCE_DEFAULT`.
- Upstream, read 2026-12-29 (developer.android.com, views/notifications/channels): `IMPORTANCE_DEFAULT` "Makes a sound", only `IMPORTANCE_HIGH` also "appears as a heads-up notification"; an app cannot change a channel's importance once it is created, but can change its name and description.

## Decisions

- **The alerts are cached with the cards.** `App::proposals` keeps the cards until the store changes, because they can be large; the alerts come from the same read, so an approval's change reads no review again.
- **A review alerts exactly when its card shows.** One without a card yet, or with a card that does not parse, has neither.
- **A review blocked before the user said yes** (its tests fail after an update of PiDroid) reads `PiDroid asks for your review`: nothing was tried.
- **Icon:** `ic_menu_view`, an Android drawable like the other channels'.

## Review Focus

- The card is prepared in the background after a start: the notification follows without the app being opened.
- Yes, then Home: the old notification does not return while installing; a failure is a new tag, so it sounds.
- Installed, dismissed, withdrawn, replaced, agent stopped: the notification goes.
- A review among approvals and dialogs takes no other kind's place.

---

### Task 1: The reviews' alerts

**Files:** Modify `core/pidroid-core/src/ui/inbox.rs`, `ui/app.rs`, `app.rs`, `waker.rs` (comments). Test: `ui/inbox.rs`, `tests/ext_propose.rs`.

**Interfaces:**
- Produces: `ui::inbox::review_alerts<'a>(shown: impl DoubleEndedIterator<Item = &'a Review>) -> Vec<Alert>` (`shown` oldest first); `app::ReviewCards { store, generation, bindings, cards, alerts }`, the cache behind `App::proposals`.

- [ ] Unit tests: the exact JSON of a waiting and a failed review with a version, card and reason that must not show; none while applying or preparing; a new tag after a failure; blocked and never tried; the newest five.
- [ ] Integration tests with `RecordingPlatform`: proposed then dismissed; a failed install alerts under a new tag; withdrawn; a card prepared again at the start, and the shutdown.
- [ ] Run, expect a failure; implement; run, expect a pass with `ui_inbox` too.
- [ ] Commit with Task 2: Android has no channel for these alerts without it.

### Task 2: The channel

**Files:** Modify `ui/android/app/src/main/java/app/pidroid/notify/AskNotifier.kt`. Test: `AskNotifierTest.kt`.

- [ ] Tests: channel id, name and importance, no action, route and lock screen; a failed attempt's tag sounds while the first stays silent.
- [ ] Run, expect a failure; add the channel; run, expect a pass. Commit.

### Task 3: The journey `review_from_notification`

**Files:** Modify `ui/integration_test/app_test.dart`, `ui/integration_test/shards.txt`, `docs/testing/user-journeys.md` (J70).

- [ ] The assistant proposes an extension; Home, the shade, a tap on `PiDroid asks for your review`; the Inbox shows the card; Dismiss ends it.
- [ ] On an emulator with `approval_from_notification` and `question_from_notification`, then suite `notify`. Commit.

### Task 4: Check

- [ ] `scripts/pr-checks.sh` on the final commit.
