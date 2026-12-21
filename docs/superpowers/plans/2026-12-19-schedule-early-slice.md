# Scheduling, early one-shot slice: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rework PR #146's `scheduled-actions` built-in into the `schedule` built-in of the Phase 15 design: one-shot
schedules that post a reminder, run the agent, or both. Creating one needs approval. Times are in the phone's zone.
Alarms survive the awake cap, and a reminder can wait for the user to tap it.

**Architecture:** The extension logic stays in JavaScript (`runtime-js/src/builtins/schedule/`): the tools, one durable
task per schedule, notifications through `pidroid:device`, and transcript entries. Rust and Kotlin/Dart add only
generic pieces that JS cannot do: a capability root `/schedules`, time-zone host calls (`jiff`), a must-fire alarm
in the wake report, a notification tap delivered as a durable signal, and a "scheduled" marker in the feed.

**Tech Stack:** TypeScript on QuickJS with `@earendil-works/pi-durable` 1.8.0 (the APIs used here are unchanged in
1.10.0), Rust (`jiff` 1.1.1), Kotlin, Flutter.

**Spec:** `docs/superpowers/specs/2026-12-07-pidroid-v2-conversation-tree-design.md` (F4, F6, F7, "Phase 9:
scheduling", R2/R4/R7, OQ-10/11/16/17/21), as amended by the decisions below (owner, 2026-12-19, PR #146 review).
Epic `pid-zjnl`.

## Decisions (owner-approved shape, 2026-12-19)

Task 9 records each in the design doc. Where this differs from the design, the design changes.

1. **Early slice:** one-shot only, delivered into the creating conversation (the design's `target: "this"`).
   Recurrence, `target: "new"`, reporters, background subagents and the Schedules screen stay in `pid-zjnl`.
2. **Names:** extension `schedule`; tools `schedule_create`, `schedule_list`, `schedule_cancel`; task `pidroid.schedule`;
   doc `schedule.items`; cancel signal `schedule.cancel`; request id `sched:<taskId>:1`; entry kinds
   `pidroid.scheduled-input` (input the agent answers) and `pidroid.scheduled-notice` (passive reminder entry).
3. **Capability:** `write /schedules/<conversationId>`, default **ask**, no lasting grant (Once only). The card shows
   label, when, message, prompt, start and report. It replaces the design's `schedule:create` (written before the path model).
4. **Tool arguments** (flat, like the PR; recurrence will add flat fields later):
   `label` (1–100 chars, required), `at` (local `YYYY-MM-DDTHH:MM`, or ISO with `Z`/offset) or `after` (`"20m"`, `"2h"`,
   `"1d"`; exactly one of the two), `message?` (≤ 1,000, for the user), `prompt?` (≤ 4,000, for the agent; at least one
   of `message`/`prompt`), `start?: "due" | "on_open"` (default `"due"`; `"on_open"` needs both `message` and `prompt`),
   `report?: boolean` (default false; needs `prompt`).
5. **Use cases:** `message` only: notification plus a notice entry, no agent run. `message`+`prompt`+`on_open`:
   notification, then the prompt is delivered when the user taps it. `prompt`+`report`: agent runs, then a notification
   with the start of its reply. `prompt` alone: silent run.
6. **Notifications from JS** through `pidroid:device` `notify` with `conversationId` (default-allow, so a background task
   may post; F4 item 3 and OQ-21 are wrong about `CapabilityRequired`). The agent's prompt is never notification text.
7. **Report text:** the first paragraph of the agent's final reply, at most 300 chars, cut on a code-point boundary.
   The delivered input tells the agent its reply's first sentence is shown in a notification. Unanswered:
   `"<label>" didn't finish.` The report wait ends after 24 h (a failed run stays queued under `afterFailedRun: "keep"`,
   and Rust already files its Inbox notice).
8. **Cancel by signal**, as the PR does: a tool cannot `abortTask` another task (`ToolExecutionApi` has none). Design F7
   changes. The task's `abort` hook stays for host aborts.
9. **Time:** Rust host calls resolve local times in the phone's zone (`jiff`, compatible disambiguation: a gap time runs
   at the next valid instant, a repeated time at its first occurrence). The `schedule` section names the zone and
   today's local date (a cache-stable text that changes once a day). Times shown to the model are local with the zone.
10. **Limits:** at most 20 live schedules across the app; due at least 1 minute and at most 366 days ahead.
11. **Awake cap:** the wake report gains `alarmAt` (the earliest sleep of a `pidroid.schedule` task). Under the cap's pause
    Rust keeps an alarm-only plan at `alarmAt`, and that alarm clears the pause. A user Stop still pauses everything (F6 item 3).
12. **Tap delivery:** a notification may carry `tap: {taskId, key}`. Tapping it opens the conversation and delivers the
    `pidroid.notification-tapped` signal to that task under that key. The key is a random nonce the task generates and
    keeps in its checkpoint, so another app forging the launch intent cannot guess it.
13. **Feed:** user entries gain origin `scheduled` (Rust `cap()`, Dart marker). Text is `Scheduled: <label>`, plus the
    message when there is one.
14. **Delivery input** uses `whenBusy: "followUp"`, `onAbort: "keep"`, and is admitted with `handle.admit(tx, …)` in the
    same commit as the status change (README L648-660: admission before any table write).

## Global Constraints

- Offline: nothing here touches the network.
- No migration code (pre-release data policy): the renamed doc, task and signal start fresh.
- Dependencies: `jiff = "=1.1.1"` is the only new crate (already in `core/Cargo.lock` via gix; widely used). No new npm
  package.
- CLAUDE.md rules for code comments (no plan/task labels, no history), copy, commits by path, and never formatting
  generated code.
- Testing cadence: each task runs only its focused tests (`cd runtime-js && node --test test/<file>.test.mjs`,
  `cd core && cargo nextest run -p pidroid-core --test <file>` or `cargo nextest run -p pidroid-core <module>::`,
  `cd ui && flutter test test/<file>`). Task 10 runs the full `scripts/test.sh`.
- Bundling in node tests is slow (minutes); run single files.

## Review Focus

1. A schedule cancelled while its task is waking → the action is not delivered, and the list says "cancelled" (Task 7 test).
2. A crash or rerun of the deliver phase → exactly one input in the transcript (Task 7 replay test).
3. `at` without an offset in a non-UTC zone, and on a DST gap day → fires at the local wall time (Task 1 and Task 6 tests).
4. A sleeping schedule while the awake cap pauses → its alarm stays armed and firing it clears the pause (Task 3 test).
5. A forged or stale tap (wrong key, finished task) → nothing is delivered and nothing throws (Task 4 test).

---

### Task 1: Time-zone host calls (Rust)

**Files:**
- Modify: `core/Cargo.toml` (workspace dep), `core/pidroid-core/Cargo.toml`
- Modify: `core/pidroid-core/src/broker/clock.rs` (zone name on `Clock`)
- Create: `core/pidroid-core/src/zone.rs`; register it in `src/lib.rs` and the host table in `src/agent.rs` (next to
  `html_text::host_fns`, ~L4141)
- Test: `core/pidroid-core/tests/time_fns.rs`, unit tests in `zone.rs`

**Interfaces:**
- Produces host calls (JSON in, JSON out; errors `"BadHandle: <reason>"` like `run_failed`):
  - `time_now` `{}` → `{ms: number, local: "YYYY-MM-DDTHH:MM", date: "YYYY-MM-DD", weekday: "Saturday", zone: "Europe/Berlin", offset: "+01:00"}`
  - `time_resolve` `{local: "YYYY-MM-DDTHH:MM"}` → `{ms, local, zone, offset}` (`local` is the resolved wall time:
    differs from the input only for a gap time)
  - `time_local` `{ms: number}` → `{ms, local, zone, offset}`
- `Clock::zone(&self) -> jiff::tz::TimeZone` (default: `TimeZone::system()`, falling back to UTC);
  `ManualClock::set_zone(&self, iana: &str)`.

- [ ] **Step 1:** Add `jiff = { version = "=1.1.1", default-features = false, features = ["std", "tz-system", "tzdb-zoneinfo", "tzdb-concatenated", "tzdb-bundle-platform"] }`
  to `core/Cargo.toml` workspace deps and `jiff = { workspace = true }` to pidroid-core. `cargo tree -p pidroid-core -i jiff`
  shows one jiff 1.1.1.
- [ ] **Step 2: Failing tests** in `tests/time_fns.rs` with a `ManualClock`:
  - `resolve_uses_the_phone_zone`: zone `America/Los_Angeles`, `{local:"2027-01-04T09:00"}` → `ms` = `2027-01-04T17:00Z`, `offset` `"-08:00"`.
  - `resolve_gap_runs_at_next_valid_instant`: zone `America/New_York`, `"2027-03-14T02:30"` → `local` `"2027-03-14T03:30"`, `offset` `"-04:00"`.
  - `resolve_repeated_time_takes_the_first`: `America/New_York`, `"2027-11-07T01:30"` → `offset` `"-04:00"`.
  - `now_reports_date_weekday_and_zone`: clock at `2026-12-19T23:30Z`, zone `Europe/Berlin` → `date` `"2026-12-20"`, `weekday` `"Sunday"`.
  - `bad_local_is_refused`: `"2027-01-04 09:00"`, `"2027-13-01T09:00"` and a missing `local` each → `Err` starting `BadHandle:`.
- [ ] **Step 3:** Run `cd core && cargo nextest run -p pidroid-core --test time_fns`. Expected: FAIL (unknown host function).
- [ ] **Step 4:** Implement `zone::host_fns(clock: Arc<dyn Clock>) -> HostTable` with `jiff::civil::DateTime::strptime`
  or `parse` on exactly `%Y-%m-%dT%H:%M`, then `tz.to_ambiguous_zoned(dt).compatible()`. Zone name:
  `tz.iana_name().unwrap_or("UTC")`. Use the same `Arc<dyn Clock>` the broker uses, so tests and `SystemClock` agree.
- [ ] **Step 5:** Run the tests again. Expected: PASS. Also `cargo nextest run -p pidroid-core broker::clock`.
- [ ] **Step 6:** Commit `core/Cargo.toml core/Cargo.lock core/pidroid-core/Cargo.toml core/pidroid-core/src/zone.rs core/pidroid-core/src/lib.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/broker/clock.rs core/pidroid-core/tests/time_fns.rs`.

### Task 2: Capability root `/schedules` (Rust + JS mirror)

**Files:**
- Modify (Rust, `core/pidroid-core/src/broker/`): `path.rs` (`Root::Schedules`, `as_str`, `parse`, builder `schedules(conversation_id)`, `family_root` → the path itself), `request.rs` (args checker + `Request::schedule`), `grants.rs` (`verb_fits`: write only; `validate_spec`), `capability.rs` (`default_mode` → `Mode::Ask`), `approvals.rs` (`lasting_offered` false and `lasting_grant` none for this root), `card.rs` (`line`, `card_details`, `grant_sentence`)
- Modify: `core/schema/capabilities.schema.json` (path and args descriptions), `core/schema/tests/path-vectors.json`
- Modify (JS): `runtime-js/src/paths.ts` (`schedulePath`), `runtime-js/src/approvals.ts` (`scheduleRequest`), regenerate `runtime-js/src/generated/capabilities.d.ts` (`npm run gen:types`)
- Test: `core/pidroid-core/tests/paths.rs`, `tests/capabilities.rs`, `tests/broker.rs`, `runtime-js/test/paths.test.mjs`, `runtime-js/test/generated.test.mjs`

**Interfaces:**
- Path: `/schedules/<conversationId>` (decimal id, checked as `valid_conversation_id` in `agent.rs` does).
- Request args (keys sorted, all strings except `report`): `label` (1–100), `when` (1–64, the agent's literal: `"2027-01-04T09:00"` or `"in 2h"`), `message?` (≤ 1,000), `prompt?` (≤ 4,000), `start?` (`"due"|"on_open"`), `report?` (bool). Unknown keys refused.
- JS: `schedulePath(conversationId: string): string`; `scheduleRequest(args: {label: string; when: string; message?: string; prompt?: string; start?: "due" | "on_open"; report?: boolean}, conversationId: string): Request` with `verb: "write"`.
- Card: line `schedule work for later in this conversation`; detail rows `Label`, `When`, `Message`, `Prompt` (each cut by `card_text`), `Starts` (`when due` / `when you tap the reminder`), `Reports back` (yes/no). Grant sentence: `Schedule work for later`.

- [ ] **Step 1: Failing tests:**
  - path vectors: build `{root:"schedules", conversation:"42"}` → `/schedules/42`; parse refuses `/schedules`, `/schedules/abc`, `/schedules/42/x`.
  - `capabilities.rs`: `default_mode(write /schedules/42)` is `Ask`; `read`/`call` on it are refused by `verb_fits`.
  - `broker.rs`: an approval for it offers no lasting scopes (`lasting_offered` false); its card has the six detail rows in that order, and a 5,000-char prompt is refused as an argument.
  - `paths.test.mjs`: the shared vectors pass for JS.
- [ ] **Step 2:** Run `cargo nextest run -p pidroid-core --test paths --test capabilities --test broker` and `node --test test/paths.test.mjs`. Expected: FAIL.
- [ ] **Step 3:** Implement following the `Root::Ui` and `Root::Mcp` arms named in the files list. The args checker follows `mcp_checked`/`device_checked`.
- [ ] **Step 4:** `cd runtime-js && npm run gen:types`. Run all the Step 2 tests plus `node --test test/generated.test.mjs`. Expected: PASS.
- [ ] **Step 5:** Commit the files listed above.

### Task 3: Must-fire alarm under the awake cap

**Files:**
- Modify: `runtime-js/src/wake.ts` (`alarmAt` from `inspect()`), `runtime-js/src/harness-adapter.ts` (`ReportedWake.alarmAt`, ~L308-346)
- Modify: `core/pidroid-core/src/agent.rs` (`WakeState.alarm_at_ms`, `from_js`, `IDLE`), `core/pidroid-core/src/waker.rs`, `core/pidroid-core/src/app.rs` (`reapply` ~L1743, `alarm()` ~L811)
- Test: `runtime-js/test/wake.test.mjs`, `core/pidroid-core/src/waker.rs` unit tests, `core/pidroid-core/tests/app.rs`

**Interfaces:**
- `wake.ts`: `export const MUST_FIRE_TASKS: ReadonlySet<string> = new Set(["pidroid.schedule"])`; `alarmAt(inspected, now: number): number | null` returns the earliest `until` of a sleeping task whose name is in the set.
- Wake report JSON gains `alarmAt: number | null` (absent parses as null).
- Rust: `WakeState { …, alarm_at_ms: Option<u64> }`; `waker::capped(alarm_at_ms: Option<u64>) -> WakePlan` = `WakePlan { service: false, wakelock_ms: None, alarm_at_ms }`.

- [ ] **Step 1: Failing tests:**
  - `wake.test.mjs` `alarm_at_is_the_earliest_schedule_sleep`: two sleeping `pidroid.schedule` tasks (until 5,000 and 9,000) and one other task (until 1,000) → `5000`; none → `null`.
  - `waker.rs` `capped_plan_keeps_only_the_alarm`.
  - `tests/app.rs` `awake_pause_keeps_the_schedule_alarm`: drive into the cap pause (the existing `awake_paused` helpers) with `alarm_at_ms = now + 3_600_000` → the applied plan has that alarm and no service; `pause_clears_when_the_schedule_alarm_fires`: advance to the alarm and call `alarm()` → not paused, and work resumes as `keep_going` does.
  - `tests/app.rs` `user_stop_still_cancels_the_schedule_alarm`: after a user Stop, the plan is `OFF`.
- [ ] **Step 2:** Run `node --test test/wake.test.mjs` and `cargo nextest run -p pidroid-core waker:: --test app`. Expected: FAIL.
- [ ] **Step 3:** Implement. In `reapply`, replace `WakePlan::OFF` on the cap branch with `waker::capped(wake.alarm_at_ms)`. In `alarm()`, if the awake pause is on and `alarm_at_ms <= now`, call `clear_awake_pause()` first. Update the module docs at app.rs L36-60 and waker.rs to say what is true now. The existing test asserting `plan_with(…, paused=true) == OFF` stays valid (that is the user-Stop path).
- [ ] **Step 4:** Run the Step 2 tests again. Expected: PASS.
- [ ] **Step 5:** Commit the files listed above.

### Task 4: Notification tap delivered as a signal

**Files:**
- Modify: `core/schema/device-sources.json` (`/device/notify` `post` gains optional `tap`), the Rust device-arg validation it drives (`core/pidroid-core/src/device/decl.rs` arg kinds, if a new kind is needed), regenerate `runtime-js/src/generated/device-sources.ts` (`npm run gen:types`)
- Modify: `ui/android/app/src/main/java/app/pidroid/device/DeviceProvider.kt` (put `tap` in the notification's PendingIntent extras), `MainActivity.kt` / `HostChannel.kt` (pass the tap to Dart with the `chat:<id>` route), the Dart route handler in `ui/lib` that opens a conversation from a notification
- Modify: Rust ui API `core/pidroid-core/src/ui/api/mod.rs` + `ui/app.rs` (`notification_tapped(task_id: String, key: String)`, frb), which calls a new runtime export
- Modify: `runtime-js/src/harness-adapter.ts` (`deliverNotificationTap(taskId: string, key: string)`, modelled on `deliverApproval` ~L240), `runtime-js/src/pidroid/device.ts` + `modules.d.ts` (export `NotificationTapped`)
- Test: `runtime-js/test/device.test.mjs`, a Rust test next to `tests/actions.rs`, `core/pidroid-core/tests/device_sources.rs`, Dart test for the route parsing if one exists for `Routes.fromIntent`

**Interfaces:**
- `notify` args: `{title, text, conversationId?, tap?: {taskId: string, key: string}}`. `taskId` is decimal, `key` 16–64 chars of `[A-Za-z0-9_-]`. `tap` requires `conversationId`.
- `pidroid:device` exports `NotificationTapped: SignalToken<{at: number}>`, name `pidroid.notification-tapped`, version 1.
- `deliverNotificationTap(taskId, key)` commits `tx.signal(taskId, NotificationTapped, key, {at: now})` and swallows a closed or unknown task (no throw, logs at debug).
- The `tap` is not shown on any card or in `card.fields`.

- [ ] **Step 1: Failing tests:**
  - `device.test.mjs` `notify_passes_tap_through`: the `device_call` args include `tap` unchanged; `notify_tap_requires_conversation`: refused `invalid_args`.
  - Rust `device_sources.rs`: a `tap` key of 8 chars or with `/` is refused; a valid one passes.
  - JS `notification_tap_wakes_the_waiting_task`: a test task sleeps on `NotificationTapped.key("k1234567890abcdef")`; `deliverNotificationTap(id, that key)` wakes it; with the wrong key it stays asleep; for a terminal task it resolves without throwing.
  - Rust `notification_tapped_reaches_the_runtime` (pattern of `tests/actions.rs`).
- [ ] **Step 2:** Run the focused tests. Expected: FAIL.
- [ ] **Step 3:** Implement end to end. Kotlin: extras `EXTRA_TAP_TASK`, `EXTRA_TAP_KEY` on the existing content intent; distinct request codes per notification so extras are not merged.
- [ ] **Step 4:** Run the focused tests, plus `cd ui && flutter test` for the touched Dart file, and `cd ui/android && ./gradlew :app:compileDebugKotlin` (needs `mise run setup-android`). Expected: PASS / BUILD SUCCESSFUL.
- [ ] **Step 5:** Commit the files listed above.

### Task 5: "Scheduled" entries in the feed and export

**Files:**
- Modify: `runtime-js/src/ui-feed.ts` (`SCHEDULED_INPUT_KIND = "pidroid.scheduled-input"`, `SCHEDULED_NOTICE_KIND = "pidroid.scheduled-notice"`, `MESSAGE_KINDS`, `shapeEntry`), `runtime-js/src/export-md.ts` (label)
- Modify: `core/pidroid-core/src/ui/conversation.rs` (`cap()` ~L601 keeps origin `scheduled`), `ui/lib/conversation/conversation_page.dart` (`_UserBubble` origin switch ~L478: icon `Icons.schedule`, label "Scheduled")
- Test: `runtime-js/test/ui-feed.test.mjs`, `runtime-js/test/export-md.test.mjs`, the Rust test covering `cap()`, a Dart widget test next to the existing origin tests

**Interfaces:**
- Entry data (both kinds): `{scheduleId: string, label: string, message?: string, dueAt: number}`. The notice kind is a passive `write` (no `model`); the input kind carries `model` (the delivery text).
- Shaped: `{id, role: "user", text: "Scheduled: <label>" + ("\n\n" + message when present), origin: "scheduled"}`, built from `entry.data`, never from the model content.
- Export heading: `You (scheduled)`.

- [ ] **Step 1: Failing tests:** `ui-feed.test.mjs` `scheduled_input_is_shaped_from_its_data` (model content is not in the text) and `scheduled_notice_without_model_is_shaped`; `export-md.test.mjs` `scheduled_entries_export_with_label`; Rust `cap_keeps_scheduled_origin`; Dart `scheduled_origin_shows_marker`.
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run them. Expected: PASS.
- [ ] **Step 5:** Commit the files listed above.

### Task 6: The `schedule` built-in: tools, doc, limits, section

Restructure `runtime-js/src/builtins/scheduled-actions/` into `runtime-js/src/builtins/schedule/` (`git mv`, then split).

**Files:**
- Create: `schedule/index.ts` (extension: tools, section, tasks; capability declaration), `schedule/doc.ts` (`Schedules` doc, `ScheduleItem`, `Cancel` signal, `prune`), `schedule/time.ts` (`parseAfter`, `resolveWhen`, `localText`, `relative`), `schedule/tools.ts` (`schedule_create`, `schedule_list`, `schedule_cancel`), `schedule/package.json` (name `schedule`; toolViews for the three tools, all icon `event`)
- Modify: `runtime-js/src/derived.ts`, `runtime-js/src/harness-adapter.ts` (import, package import, `installBuiltin(registry, "schedule", …)`)
- Test: `runtime-js/test/schedule.test.mjs` (bundle like `calendar.test.mjs`; fake host for `broker_check`, `broker_task_ended`, `time_*`, `device_call`)

**Interfaces:**
- Consumes: Task 1 host calls; Task 2 `scheduleRequest`; `declareCapabilities("schedule_create", (args, _cwd, conversationId) => [scheduleRequest(…)])`.
- `ScheduleItem = {id: string /* "s-<n>", n = the action task id */; taskId: number; label: string; message?: string; prompt?: string; start: "due" | "on_open"; report: boolean; dueAt: number; createdAt: number; status: "pending" | "waiting" | "running" | "done" | "cancelled" | "failed"; finishedAt?: number; note?: string}`. `waiting` = notified, waiting for the tap; `running` = delivered, waiting for the report.
- `prune(items)` keeps all unfinished items and the 20 most recent finished ones.
- `resolveWhen(args, now, context): Promise<{dueAt: number} | {error: string}>`: `after` → `now + parseAfter`; `at` with `Z`/offset → `Date.parse`; `at` matching `^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$` → host `time_resolve`; anything else → error text.
- `schedule_create` returns text naming the id, the local due time with zone (`time_local`), the relative time, and what will happen (notify / run / wait for tap / report). It creates the task `pidroid.schedule` (Task 7 defines it; this task registers a stub whose phases Task 7 fills) with `ownership: {kind: "conversation", …}`, `background: true`, and writes the item in the same `api.commit`.
- Live limit: count via `tx.scanTasks({kind: "pidroid.schedule"}, 21)` filtering non-terminal; the 21st is refused with `You already have 20 scheduled actions. Cancel one first.`
- Section `schedule`: `The phone's time zone is <zone>. Today is <weekday>, <date>.` + pending/waiting items, each `<id> "<label>" due <local> <zone>` (no relative times: the section must stay cache-stable).
- `schedule_list` reconciles statuses by building new objects and applying them only inside `api.commit` (never mutating a snapshot).

- [ ] **Step 1: Failing tests** (`schedule.test.mjs`), each through a faux-model tool call or `runTool`:
  - validation: both `at` and `after`; neither; no `message` and no `prompt`; `on_open` without `message`; `report` without `prompt`; `after: "30s"` (under 1 minute); `at` in the past; 367 days → each an error result with a sentence, and no task created.
  - `at_without_offset_uses_the_phone_zone`: fake `time_resolve` returns ms for `America/Los_Angeles`; the item's `dueAt` equals it and the result text says `09:00 America/Los_Angeles`.
  - `declares_a_schedule_capability`: `declarationOf("schedule_create").declare({label:"x", after:"2h", prompt:"p"}, "/", "42")` deep-equals `[{verb:"write", path:"/schedules/42", args:{label:"x", prompt:"p", when:"in 2h"}}]`.
  - `twenty_first_live_schedule_is_refused`.
  - `replay_creates_one_schedule`: re-running the same tool call (same `api.taskId`) leaves one item and one task.
  - `list_reconcile_persists`: a task terminal with `completed` while its item is `running` → after `schedule_list`, a fresh `snapshot` shows `done`, and the first snapshot object was not mutated.
  - `cancel_unknown_and_finished`: unknown id → error; a `done` item → `s-N already finished.`
  - `fork_starts_empty`: the doc in a fork has no items.
  - `section_is_stable_text`: two renders an hour apart on the same day are byte-identical.
- [ ] **Step 2:** `cd runtime-js && node --test test/schedule.test.mjs`. Expected: FAIL.
- [ ] **Step 3:** Implement. Fix the PR's minor findings as you go: correct singular/plural (`1 hour`, `2 hours`), `Array.from(text).slice(…)` for truncation, no memo comment that misstates the dedupe (the deterministic id plus the existing-item check give it).
- [ ] **Step 4:** Run `node --test test/schedule.test.mjs test/derived.test.mjs` and `npm run typecheck`. Expected: PASS, apart from the known `catalog_digests` ENOENT when `dist/a2ui-catalog.json` is absent.
- [ ] **Step 5:** Commit `runtime-js/src/builtins/schedule runtime-js/src/builtins/scheduled-actions runtime-js/src/derived.ts runtime-js/src/harness-adapter.ts runtime-js/test/schedule.test.mjs`.

### Task 7: The `pidroid.schedule` task: due, deliver, wait for tap, report

**Files:**
- Create: `runtime-js/src/builtins/schedule/task.ts`
- Modify: `runtime-js/src/builtins/schedule/index.ts` (register the task)
- Test: `runtime-js/test/schedule.test.mjs` (fake clock: `Harness.open(storage, {models, registry, now: () => t, setTimer: (cb) => { timers.push(cb); return () => {}; }}, ctx)`; advance `t`, `harness.resume()`, run captured timers, `waitForIdle`)

**Interfaces:**
- Consumes: Task 4 `NotificationTapped` and `notify(…, {tap})`; Task 5 entry kinds; Task 6 doc and item.
- Task input: `{scheduleId, label, message?, prompt?, start, report, dueAt}`. Checkpoint phases:
  - `wait` → sleep `until: dueAt`, signals `[Cancel.key("cancel")]`, next `due`.
  - `due` → on a cancel wake, or an item not `pending`: finish. If `message`: `notify({title: label, text: message, conversationId, tap?}, context)` (`tap` only for `on_open`, key = a 32-char random nonce from `crypto.getRandomValues`, generated in the commit that enters `due` and stored in the checkpoint), and append a `pidroid.scheduled-notice` passive write. No `prompt` → item `done`, terminal. `on_open` → item `waiting`, sleep signals `[Cancel.key("cancel"), NotificationTapped.key(nonce)]`, `until: dueAt + 7 days`, next `deliver`. Otherwise → `deliver`.
  - `deliver` → one `runtime.commit`: `const handle = await runtime.conversation(conversationId, context)` before the commit; inside, read `tx.doc(Schedules)`; if the item is not `pending`/`waiting` → terminal; else `await handle.admit(tx, {type: "input", requestId: "sched:<taskId>:1", content: deliveryText(input), whenBusy: "followUp", onAbort: "keep", entry: {kind: "pidroid.scheduled-input", data}, …(report ? {notify: {taskId: task.id, key: "settled"}} : {})})`; then set the item `running` (report) or `done`, and return sleeping (`signals: [SubmissionSettled.key("settled")]`, `until: now + 24 h`, next `report`) or terminal. An expired `on_open` wait (7 days) → item `done` with note `not opened`, nothing delivered.
  - `report` → `readSignal(SubmissionSettled, "settled")`; answered → `runtime.entry(value.answer)`, first paragraph of the assistant text (≤ 300 code points) → `notify({title: label, text, conversationId})`; unanswered → `notify({title: label, text: '"<label>" didn\'t finish.'})`; expired → no notification, note `no reply within a day`. Item `done` or `failed`, terminal.
  - Notification failures (`DeviceError`) are recorded in `item.note` and never stop delivery.
- `deliveryText(input)`: states that this is the scheduled action "<label>" the user set up, gives the prompt, and says: `If report is on: "Your reply's first sentence is shown to the user in a notification, so start with a one-sentence summary of the outcome."`

- [ ] **Step 1: Failing tests:**
  - `message_only_notifies_and_writes_a_notice`: at due, one `device_call` notify with `title` = label, `text` = message, `conversationId`; one notice entry; no agent turn; item `done`.
  - `prompt_runs_once_in_the_conversation`: at due, one `pidroid.scheduled-input` entry with request id `sched:<id>:1`; the faux agent answers; item `done`.
  - `rerun_of_deliver_admits_once`: run the `deliver` phase twice (simulate a crash after the commit) → one input.
  - `cancel_racing_deliver_does_not_deliver`: commit a cancel signal and item `cancelled` after the task wakes but before `deliver` → no input, item stays `cancelled`.
  - `on_open_waits_for_the_tap`: at due, notify carries `tap` with a 32-char key; no input until `deliverNotificationTap(taskId, key)`, then one input; a wrong key delivers nothing.
  - `report_notifies_with_the_reply_summary`: faux reply `"Build passed.\n\nDetails…"` → second notify text `"Build passed."`; the prompt text appears in no notification.
  - `restart_while_sleeping_delivers_once`: close the harness while sleeping, reopen on the same `MemoryStorage`, advance past due → one input.
  - `notify_rate_limited_still_delivers`: notify throws `DeviceError rate_limited` → the input is still delivered, and `item.note` names `rate_limited`.
- [ ] **Step 2:** Run `node --test test/schedule.test.mjs`. Expected: the new tests FAIL.
- [ ] **Step 3:** Implement `task.ts`.
- [ ] **Step 4:** Run `node --test test/schedule.test.mjs` and `npm run typecheck`. Expected: PASS.
- [ ] **Step 5:** Commit `runtime-js/src/builtins/schedule runtime-js/test/schedule.test.mjs`.

### Task 8: Tool copy and model guidance

**Files:**
- Modify: `runtime-js/src/builtins/schedule/tools.ts` (descriptions), `index.ts` (section)
- Test: `runtime-js/test/schedule.test.mjs` (snapshot of the tool descriptions' key sentences)

- [ ] **Step 1:** Write the `schedule_create` description so the model picks the right use case:
  - Reminder → `message` only.
  - "Remind me and do it when I'm back" → `message` + `prompt` + `start: "on_open"`.
  - "Do X at 9 and tell me" → `prompt` + `report: true`.
  - Silent follow-up → `prompt`.

  It also says: `label` is the notification title; `message` is shown to the user, so write it for them; `prompt` is
  for you later, so make it self-contained; prefer a local `at` without an offset; the user approves each schedule on
  a card.
- [ ] **Step 2: Test** `create_description_names_each_use_case` asserts that the description contains `start: "on_open"`, `report`, and `shown to the user`.
- [ ] **Step 3:** Run `node --test test/schedule.test.mjs`. Expected: PASS. Commit.

### Task 9: Design doc, tickets, PR text

**Files:**
- Modify: `docs/superpowers/specs/2026-12-07-pidroid-v2-conversation-tree-design.md` (a "Phase 9 early slice (PR #146)" subsection, plus amendments to F4 item 3, F6 item 2, F7 cancel and limits, OQ-11, OQ-21 and the capability name, per Decisions 2–13)
- Modify: `.tickets/pid-tshl.md` (tags spacing, single acceptance section), `.tickets/pid-m6u3.md`, `.tickets/pid-prqv.md` (acceptance in its own section), `.tickets/pid-q3sb.md` (dep on Task 1's ticket; "schedule" naming)
- Create tickets under `pid-zjnl` (`scripts/tk create … --parent pid-zjnl --tags phase-15,…`), each depending on `pid-d2n7` like the epic:
  - recurrence (`every`/`daily`/`monthly`, `schedule_next`, coalescing, overlap)
  - `target: "new"` children with reporter and background subagents
  - Schedules screen, transcript schedule cards and a Start button for `on_open` items
  - fake-clock emulator journey (one-shot across a process kill, awake-cap pause, cancel)
  - show a user Stop's effect on schedules ("paused since you stopped the app")
- Update the PR #146 description: what it delivers, the decisions, and the follow-up tickets.

- [ ] **Step 1:** Edit the design doc and tickets; run `scripts/tk dep cycle` (expect no cycles) and `scripts/tk show pid-zjnl`.
- [ ] **Step 2:** Commit the doc and `.tickets/` by path.

### Task 10: Milestone verification

- [ ] **Step 1:** `mise exec -- scripts/test.sh` (with `ANDROID_HOME`/`ANDROID_NDK_HOME` set via `mise run setup-android`; see `docs/agent-memory/cloud-toolchain.md` and `cloud-disk.md`). Expected: all steps pass. Record any step skipped for a missing tool and why.
- [ ] **Step 2:** Whole-branch review (superpowers code reviewer) on `5ef163d1..HEAD`; fix Critical/Important findings; ticket deferred minors.
- [ ] **Step 3:** Push `scheduled-actions-builtin`; update the PR description.
