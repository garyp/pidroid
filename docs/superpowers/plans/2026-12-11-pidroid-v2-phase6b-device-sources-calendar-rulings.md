# Phase 6b rulings: device sources and the calendar

Records for [the plan](2026-12-11-pidroid-v2-phase6b-device-sources-calendar.md), written at the phase-end task
(2026-12-11). Sections: P1–P35 and what changed, pre-flight rulings H1–H19, ledger rulings, owner decisions, deferred
review minors, design defects, the phase-end runs and `bootMs`, owner questions, and what comes next.

## 1. The plan's decisions P1–P35 and any change

| P | Plan decision | Change during the phase |
|---|---|---|
| P1 | Hand-written recurrence-text parser, no ical4j | Kept. Owner (2026-12-11): ical4j.github.io docs not needed; P1 stands. Task 7 M1 fix: an unprefixed `RDATE`/`EXDATE` value is UTC (AOSP `RecurrenceSet.parseRecurrenceDates` L146–148), commit in Task 8 |
| P2 | `gen-device-sources.mjs` run by `npm run gen:types`, committed output, freshness test | Changed by H7: `gen:types` takes no argument; both freshness tests run their script directly |
| P3 | Export names (`share`, `notify`, `open`, `calendar.{list,events,search,event}`) with `.request`, `.schema`, `.toolSchema` | Kept |
| P4 | B47 applies to share, notify and open | Kept. Task 5 I1: the plan's description sentence about the gate was wrong (design defect 11) |
| P5 | One helper `deviceToolResult` | Kept; Task 6 added one entry per line (design defect 10); H16 records that B25's "public imports only" is narrowed |
| P6 | `result.list.uncoveredCount` | Kept |
| P7 | `choices.askArg`; no card when nothing is left to pick | Kept; H11: the picker preselects as the generic rule says |
| P8 | `askArg` dropped from the platform arguments | Kept |
| P9 | `result.item` for a single result | Kept; H3 and H10 define fail-closed and the `keys` form |
| P10 | Kotlin writes `gone`, `hidden`, its `truncated`; Rust writes the rest | Changed by H1: Rust fills `truncated`, `notes` and the `uncoveredCount` pointer on every list result, with or without a `ListCheck` |
| P11 | Calendar columns not repeated on each event | Kept; an owner question (below) against owner decision 15 |
| P12 | Time arguments and defaults | Kept |
| P13 | `CONTENT_SEARCH_URI` by default, `LIKE` fallback | Kept: Task 8's emulator run found no fallback needed. H12: three `Standup` occurrences, not four |
| P14 | Not relying on `QUERY_ARG_LIMIT` | Kept |
| P15 | Occurrence ids from `baseEventId` and the recurrence id | Kept; needs the series row for an exception (design defect 9) |
| P16 | Occurrences carry series rules as `pidroid.app:series*`; `recurrenceIdTimeZone` always | Kept; Task 3 review I1: an exception row carries the series rules too (the mapper takes the series row, read once per query) |
| P17 | Date-only `UNTIL` | Kept |
| P18 | Mapper on plain Kotlin values; `JsonOut` text; golden `mapped.json` | Kept; H17 (`JsonOut` text, schema picked by `@type`); H14 (the byte stop measures `JSONObject(entry).toString()`) |
| P19 | `REPLY_BYTES` stop | Changed by Task 8b: the `deviceSources` debug op dropped `ops.replyBytes`; `reply_cap_matches_declaration` became a plain JVM test reading `core/schema/device-sources.json` |
| P20 | Seeder, `WRITE_CALENDAR` in the debug manifest, `grant` drive | Kept; no fallback was needed (the `calendar` grant covers `WRITE_CALENDAR`, Task 8). The seeder writes the exception as a sync adapter (`original_sync_id`) because `CONTENT_EXCEPTION_URI` refused `DTEND` |
| P21 | Settings → Device access mechanics | Kept; Task 10 M1: the `blocked` rule misreads a dismissed first request as blocked (no public API signal) |
| P22 | `GrantsPage(pathPrefix:)` | Kept; Task 10 I1: a filtered page has no Revoke all |
| P23 | J51–J53, `ui` 44, `calendar` suite, `all` 57 | Changed: the `calendar` suite is 8 tests (Task 8b moved two to JVM and Robolectric tests), so `all` is 57, not 59 |
| P24 | Mid-phase milestone | Done in Task 9 |
| P25 | Copy | Kept |
| P26 | `/device/open` sentence below a site root | Kept |
| P27 | Play channel | Owner question 1 |
| P28 | `pidroid.app:` prefix | Owner question 2 |
| P29 | Installed extensions: wrapper yes, framing no | Kept; in Known limits (Task 13 copy) |
| P30 | Calendar tool registration | Changed by H6: the tool-view icon is `event`, not `calendar` |
| P31 | JMAP `Calendar` property names | Kept; H4 adds `pidroid.app:accountName` and `myRights` as an object |
| P32 | Architecture spec edits | Done in Task 13 (§3, §7.9, §9, §10, §11, §12) |
| P33 | 6a backlog items taken | Kept |
| P34 | All-day events across zones | Kept |
| P35 | RFC 8984 names, not JSCalendar-bis | Kept. Datatracker state on 2026-12-11: `draft-ietf-calext-jscalendarbis-25`, Proposed Standard, "Submitted to IESG for Publication", IESG state "Waiting for AD Go-Ahead", not an RFC: unchanged since the plan. The spec §12 records the switch |

## 2. Pre-flight rulings H1–H19

All adopted by the controller (pre-flight scan, 43 rows, in `preflight.md`).

| H | Ruling | Task |
|---|---|---|
| H1 | On every `list` result, with or without a `ListCheck`, `check_reply` writes `truncated: false`, `notes: []` and the `uncoveredCount` pointer as 0 when Kotlin left them out; `None` still skips the coverage drop, entry check and row cut | 1 |
| H2 | New test op `rows` (limit, `rows.json`) for the items-list tests; `items` left alone | 1 |
| H3 | A `result.item` that is missing, not a string or not the filled path's item is `device_error {detail: "reply names another item"}`; `entry` fixtures echo `args["item"]` | 1 |
| H4 | The lint follows a local `$ref` (depth-bound); `jmap-calendar.json` types `pidroid.app:accountName` and `myRights` | 1, 3 |
| H5 | The genericity grep is `grep -rn calendar core/pidroid-core/src \| grep -v '_calendar_date'`; allowed hits are comments, test code and the schema file names in `result.rs` | 3, 13 |
| H6 | Tool-view icon `event` (11 entries in `TOOL_VIEW_ICONS`) | 6 |
| H7 | `gen:types` runs both scripts with no arguments; freshness tests call each script directly | 4 |
| H8 | `core/schema/device/error.json` is the source of the `toolSchema` error branch | 4 |
| H9 | `ListCheck.limit` is the `limitArg` value, else the int kind's declared default, else none | 1 |
| H10 | An entry is covered only if its item set is non-empty and every key is covered; an entry with no item is `invalid` | 1 |
| H11 | `askUser` picker preselects as the generic rule says | 2 |
| H12 | Three `Standup` occurrences, not four | 8 |
| H13 | Selection is `visible = 1 AND sync_events = 1`; seeder sets `SYNC_EVENTS`, owner access level, `VISIBLE = 0` on Hidden | 8 |
| H14 | The handler measures each entry with `JSONObject(entry).toString()` bytes | 8 |
| H15 | `DeviceAccessPage` takes `Host`, not `PidroidHost` | 10 |
| H16 | Departures from the design, each accepted (P16, P15, P4, P7, P5, P11); recorded as design defects below | 13 |
| H17 | `mapped.json` is `JsonOut` text; Rust picks the schema by `@type` | 3, 7 |
| H18 | The rulings file holds P1–P35 | 13 |
| H19 | `toolSchema` is compiled with pi-schema `compile(schema, {unresolvedRefs: "reject"})` as Durable does | 4 |

## 3. Ledger rulings (every Ruling line)

1. **ical4j not used** (P1): about 3.0 MiB with dependencies, no minify, two tz databases, Android fallback mode only. Cost if wrong: parser gaps on unusual RRULEs (shown as vendor text).
2. **H1–H19 adopted as proposed** (security: H1, H2, H3, H10, H13, H19). Cost if wrong: rework in the named task.
3. **P11 kept**; tell the owner at phase end against owner decision 15. Cost: a small mapper change if the owner wants the columns inline.
4. **Task 1: the `result.item` check runs only when a `ListCheck` is passed** (every model-facing run path). `None` callers (the choices call, `open`, debug `deviceCheck`) skip it. Cost if wrong: a future `None` caller that returns an item result skips the check.
5. **Cannot-verify (Task 1 to 8):** Task 8's `deviceCheck` passes `None` and never returns to the model. Carried to Task 8.
6. **Cannot-verify (Task 2 to 3):** the `askUser`-only-on-calendar-list lint was checked at Task 3 (`calendar_lints_clean`).
7. **Task 3: keep P16 for an exception row**: every object with `recurrenceId` carries its series' rules as `pidroid.app:series*`; Tasks 7 and 8: the mapper takes the series row (Kotlin reads the `Events` row named by `ORIGINAL_ID` once per query, cached). Cost: one extra `Events` lookup per series.
8. **Task 3 m2: an SMS alert emits `action: "display"` with `pidroid.app:method: 3`**, so RFC readers and PiDroid agree.
9. **Task 4: deep-freezing shared schemas accepted** (one extension cannot loosen another's check). Cost: none.
10. **Cannot-verify (Task 4 to 5):** Task 5's tool results carry `{error: DeviceErrorData}` matching `toolSchema`'s error branch.
11. **Task 5 I1: a user's No on the card reaches the model as `CapabilityDenied` text** (code mode throws); only device-call refusals are `{error}` data. Tool description and test comment corrected (design defect 11).
12. **Cannot-verify (Task 5):** journey text changes (`share_text`, `notify_opens_conversation`) checked at Task 9's emulator run; confirmed there.
13. **Task 5: `share` and `open_url` keep their non-count details** per the brief, against B47's counts only. The brief wins for 6b; a known gap. Cost: a small text field the model sees.
14. **Task 6: option (b)**: the model-facing text of a list result puts each entry of the declared list array on its own line (still valid JSON), in `deviceToolResult`, so Durable's whole-line cut keeps whole leading entries (design defect 10). MCP and `web_fetch` single-line outputs over the cut are a backlog item. Cost: a few bytes per entry.
15. **Task 6: `calendar_list` and `calendar_event` get short view summaries** (copy rule).
16. **Task 6: `types.rs` L121 stale doc comment deferred** to the next frb regeneration.
17. **Cannot-verify (Task 6):** `device-sources.ts` freshness test runs in `npm test` (367/367); no `agent_docs` target exists, `ext_tests` used. Cost: none.
18. **Task 7 M1 confirmed from AOSP** `RecurrenceSet.parseRecurrenceDates` L146–148 (no prefix means UTC); the fix went into Task 8 as its own commit with a `RecurrenceTextTest` case.
19. **Task 8 concerns upheld by review:** the Kotlin id cap of 500 (Rust passes every covered id when none is named; agent-named stays 50), `ownColumns` drops the joined event columns on Attendees and Reminders, the sync-adapter exception does not weaken `exception_occurrence_resolves`.
20. **Task 8b takes Task 8's m1–m6** (id cap to a sanity bound, a comment, `event` applies the visible/sync filter plus a hidden note, error text passes `utcStart`, `handler_output_validates` self-contained, import order); m7 recorded (J52 must not assume the moved Standup has attendees).
21. **Task 8b moves `reply_cap_matches_declaration` to a plain JVM test and `limit_sets_truncated` to a Robolectric test**; the device `calendar` suite goes from 10 to 8 tests, `all` from 59 to 57. `handler_output_validates` stays on the device.
22. **Task 10: the Dart permission trio and the Kotlin permission check** ruling against P21's blocked rule: recorded as M1 below; a persisted "asked once" flag was not built.
23. **Task 12: J51–J53 stay three journeys** despite the owner's lean-device guidance: each covers a path only a real device has (the system dialog; the picker card with a real provider and a grant; grant reuse and event detail). Cost if wrong: about 3–5 extra minutes per `ui` run.
24. **Owner credits (2026-12-11):** routine work on a cheaper model; Task 13 restarted on it; the final whole-branch review stays on the higher model unless the owner says otherwise.
25. **Task 13: no full `ui` rerun, `UI_ONLY` subsets instead** (owner direction after the first `ui` run failed at J51), then **reversed to one full run** because the subsets hit hidden order dependencies (below). The full run passed 44 of 44 and is the recorded `ui` result. Cost if wrong: one more 19-minute run.
26. **Owner request: run `ui` and `all` in parallel**; controller commit 613b923 puts a `flock` around the APK build and push so two suites can share a checkout, each on its own emulator. The `ui` calendar-permission reset (the emulator starts with Calendar granted, so J51 saw `On`) is in `scripts/emulator-selftest.sh`, committed with Task 13.
27. **Cannot-verify (Task 12 to 13): J53's `begin` is the `utcStart` the search returned, which ends in `Z`.** J53 passed, but the `Z` suffix itself was not seen in any log line (the test checks only that `utcStart` starts with `2027-01-14` and passes it through unchanged). Not shown directly; an assertion on the suffix is a fix-wave item.

## 4. Owner decisions recorded in the ledger (2026-12-11)

- ical4j docs not needed; P1 stands.
- Robolectric as its own test kind, a lean device suite, plain JVM tests with no Android or Robolectric; Task 8b built it (Robolectric from `gcp.mirrors.maven.org`, which has the runtime jars; Maven Central answered 429 on the 165 MB jar).
- `org.json:json` approved as a `testImplementation` for plain unit tests, replacing the hand-written `JsonText` reader (Task 8b M4): final fix wave.
- Sites granted: `android.googlesource.com`, `robolectric.org`. `robolectric.org` was granted by the owner (environment allowlist updated 2026-12-11); the ledger line recording it was written before the approval, so it stays as granted.
- Sites granted earlier: `www.rfc-editor.org` and `datatracker.ietf.org` (the RFC 8984 and JSCalendar-bis lookups, P35).
- Charts (below, under Next after 6b).

## 5. Deferred review minors

These go to the final review's fix wave. Task 13 fixes none of them.

| Task | Minor |
|---|---|
| 1 | m1 the `notes` `$ref` chain is not walked; m2 fragment percent-decoding; m3 an array-level entry error fails the whole reply; m4 `invalid_entries` test shape; m5 no test that `rows` drops uncovered entries silently |
| 2 | m1 `ask_user_deny` filter hides other grants (only item 1 is checked); m2 no negative test that a non-`askArg` `NoneAllowed` never becomes Covered; m3 a long doc line at `approvals.rs:145` |
| 3 | m3 `AbsoluteTrigger` schema (partly done in the fix round: `when` required when UTC); m4 `permission_off_notice_once` asserts the declaration's `noticeText`, not the rendered notice |
| 4 | m1 `DeviceErrorData` TS is hand-written, should be generated from `error.json`; m2 `ShareArgs` union lost (compile-time only); m3 `pointer()` resolves a non-pointer fragment to root; m4 the inliner merges a `$ref` target with its siblings; m5 `pidroid:device` module declares no types |
| 5 | m1 unchecked `JsonValue` cast; m4 unreachable `open_url` branch untested |
| 6 | a single entry over about 64 KiB reaches the model as nothing (generic framed-output limit; backlog with the MCP and `web_fetch` one-line item); `calendar_list` summary " calendars" on error; `listPointer` use undocumented for extensions; `types.rs` icon comment stale |
| 7 | M2 `eventEndTimezone` and an all-day `eventTimezone` dropped (B27 pass-through gap); M3 `JsonOut.kt:11` KDoc holds a literal U+2028; M4 a fall-back overlap's offset in a duration (comment); M5 `zoneOf` duplicated; M6 the TDD red was a compile failure |
| 8 | m7 no device test of an exception's own attendees (J52 must not assume them); the rest went to Task 8b |
| 8b | M1 plan P19 L79/L402 still name `ops.replyBytes`; M2 no end-to-end test of `event`'s hidden error; M3 `-Ppidroid.robolectric=false` still enables; M4 hand-written `JsonText` reader (owner approved `org.json:json`); M5 the plain and Robolectric runs overwrite each other's JUnit XML |
| 9 | `every_capability` has one op per source (same pattern as the other arms) |
| 10 | M1 the `blocked` rule is false after a dismissed first request; M2 `HostChannel.kt` is about 610 lines (split the permission trio into `RuntimePermissions` if it grows); M3 `_error` not cleared after a later successful read; M4 `_busy` mutated outside `setState`; M5 the Kotlin test had no observed RED |
| 11 | M1 `hostile_event_cannot_act` card-text check omits `description` and `agent_says`; M2 `invented_calendar_id` lacks a direct device-host read of calendar 99; M3 no mixed `calendarIds` `{2,5}` P9 case; M4 the JS test's byte-exact JSON layout is brittle; M5 import style |
| 12 | M1 the seed retry catches any `PlatformException` (30 s delay on a real error); M2 `toolOutput` ignores `isError`; M3 the journey docs claim unasserted things (J51's dialog only after Continue; J52 hidden not preselected); M4 `flutter build` exit-1 noise in Step 2 |

## 6. Design defects

Found by the plan (1–8), the ledger (9–11), the pre-flight (H-row departures) and the phase end.

1. The design asks `build.mjs` to generate the wrappers; the repo's pattern for generated types is a committed `gen:types` output with a freshness test (P2).
2. "Share, notify and open … keep their texts" conflicts with B47 and owner decision 18 (P4; 6a defect 8 again).
3. `notAllowed` and `askUser` are calendar names with no generic declaration field (P6, P7).
4. "Rust drops an entry whose calendar is not covered" has no mechanism for `event`, a single result (P9).
5. The `Instances` cursor already carries event columns, so the per-occurrence `Events` join is redundant, and projection `null` brings calendar columns onto every event (P11).
6. `search`'s `from?`/`to?` "range when both given" conflicts with the shared `range` rule, which refuses one alone (P12).
7. The design's journey "Turn calendar on … with `pm grant`" is impossible on run.cloud (no shell); the dialog is answered with a drive (J51).
8. The design's mapping gives every occurrence its series' `recurrenceRules` beside `recurrenceId`, which RFC 8984 §4.3.1 forbids, and omits `recurrenceIdTimeZone`, which §4.3.2 requires with it (P16).
9. P15's event id form (`baseEventId` plus the recurrence time) needs the series row for an exception, so the mapper takes it as a parameter (Task 3 Decision 4; Task 7).
10. B47's "exactly `JSON.stringify(value)`" is read as "parses to exactly the value": a list result's entries go one per line so Durable's whole-line cut keeps the leading entries (Task 6).
11. The plan's description claimed `capability_denied` means the user said No; a No on the card reaches the model as `CapabilityDenied` text, and only device-call refusals are `{error}` data (Task 5 I1).
12. Pre-flight departures (H16, recorded as design defects by H16's own ruling): P16 over the design's mapping; P15's id over `<_ID>:<begin ms>`; P4 over "keep their texts"; P7 (no card when nothing is left to pick, where the design says the picker "always shows"); P5 (the calendar extension imports the internal `device-tool.ts`, against B25's "public imports only"); P11 (above).
13. The genericity grep as written could not pass (H5), the tool-view icon `calendar` was refused by Rust (H6) and `PidroidHost` does not exist (H15): plan values that did not match the tree.

## 7. The phase-end runs and `bootMs`

`ui` 44 of 44 in 18m47s, `all` 57 of 57, `perf` 6 of 6, `scripts/test.sh` passed in 34m07s (Flutter 537, workspace 2147, remote-runtime 153, runtime-js 368); `runcloud android list --json` is `[]`. `bootMs` medians of 5: source 1,088.3 ms, bytecode 892.3 ms, preinstalled 521.0 ms, against 6a's 1,053.5, 868.0 and 506.2 (a record, not a gate; about 3% slower, within run-to-run noise). First `ui` run: failed fast at J51 because the emulator starts with the Calendar permissions granted; fixed in `scripts/emulator-selftest.sh` (reset before a `ui` launch); subsets passed J51-J53 and `budget_limit_and_count`; the owner asked for one full run, which passed 44 of 44. Subsets of `ui` cannot run `budget_limit_and_count` (needs 20 requests), `export_restore` (needs its instructions, the renamed conversation and the keyless provider) or `conversations_manage` without the journeys they follow.

## 8. Owner questions

1. **The Play channel** (design owner question 2, P27): which channel and when decides how soon the calendar design's Play items 1–8 (`READ_CALENDAR` declaration form, prominent disclosure, Data safety, generative-AI flagging, LLM data use, `USE_EXACT_ALARM`, permission auto-reset) are checked against the Play Console.
2. **The `pidroid.app` domain** (P28): approved on 2026-12-10 on the expectation it will be acquired; confirm before public release, or name the domain.
3. **Calendar columns inline** (P11 against owner decision 15): the agent gets the calendar's own columns (`calendar_displayName`, `ownerAccount`, `account_name`, …) once from `calendar_list`, not on every event. Nothing is unreachable, but it narrows "every column … for the event and its instance goes to the agent". Say if you want them inline (a small mapper change).

## 9. Next after 6b

In the owner's order, from the ledger:

1. **A2UI calls made from code mode render nothing** (seen on the owner's phone; the same calls made directly by the agent render). First item after 6b, before profiles, with systematic debugging. Fix the bug and make a UI call that renders nothing report an error to the agent (today it gets a normal-looking result).
2. **Bug report from a conversation**: the whole conversation as unmodified raw data, not the current Markdown export.
3. **Interactive charts.** The agent drew a PNG with sliders and redrew it on submit; the owner wants sliders to change the math behind the curve with no agent turn. Controller proposal: a `Chart` catalog component plus a renderer-side formula function (A2UI 1.0 `@call` property bindings, a2ui.org concepts/actions-and-functions); agent functions (`callAgentFunction` into code-mode JS) later for math beyond one formula. Check first that `a2ui_flutter` 0.6.0 and `a2ui_core` 0.10.0 support custom catalog functions, and the upstream A2UI and GenUI catalogs for a chart. Design question open with the owner: the catalog `Chart` component versus foundational primitives.
4. Backlog items named above: MCP and `web_fetch` single-line outputs over the generic cut; the final review's deferred minors (section 10). (One entry over about 64 KiB reaching the model as nothing was fixed in the final fix wave, item I2.)
5. **Hidden order dependencies among the `ui` journeys**, to be made explicit before `ui` is sharded across emulators: `set_key_boots` stores the key every later conversation needs; `budget_limit_and_count` needs at least 20 model requests from earlier journeys; `export_restore` needs `instructions_saved_and_reach_model` (instructions `Be brief.`), `conversations_manage` (the `Garden plans` conversation) and `provider_custom_keyless` (the `lan` provider); `conversations_manage` needs the conversations earlier journeys made; J53 relies on J52's grant and seeded calendars. Subset runs (`UI_ONLY`) failed on exactly these in Task 13.

## 10. Final review (whole branch, 7ba7019..25d804e) and its fix wave

No Critical findings; two Important and the must-fix minors were fixed in one wave (report: `.superpowers/sdd/2026-12-11-pidroid-v2-phase6b-device-sources-calendar/final-fix-report.md`).

Fixed:

- **I1** `events_entry_in_uncovered_calendar_dropped` (grant on calendar 2; the device answers `{2}`, `{5}`, `{2,5}`; only `{2}` survives, `keys` form); the architecture spec §10 no longer says `invented_calendar_id` covers this. Task 11 M2 `direct_read_of_invented_calendar_refused`; M3 `event_in_mixed_calendars_refused`.
- **I2** `modelJson` gives non-list results line structure (`JSON.stringify(value, null, 1)`): a 600-participant `calendar_event` keeps whole lines of content after the frame (`huge_event_keeps_whole_lines_of_content`). This also closes Task 6's "single entry over about 64 KiB". Error results are multi-line too.
- **Task 2 m2** `no_ask_arg_none_allowed_never_covered`.
- **Task 8b M4** `org.json:json` replaces the hand-written `JsonText` reader, on the plain unit-test classpath only (owner approved).
- **Task 10 M1, new minor 3, M3, M4** Turn on stays beside Android settings when blocked; the blocked copy no longer says Android will never ask; `blocked` only when the rationale flag was true before the dialog and false after (a dismissed first dialog is `denied`); `_error` clears at the start of a fresh read; `_busy` changes inside `setState`.
- **Task 7 M3** the literal U+2028 in `JsonOut.kt`'s KDoc. **Ruling 27** the `Z` suffix of `utcStart` and of `begin` is pinned by plain JVM tests.
- **Docs** the "uncommitted" wording in `user-journeys.md` Last runs; the order of §9.

Deferred (backlog, new minors from the review):

1. An occurrence whose series rules cannot be shown (an exception whose series row is missing, or an `RDATE`-only series whose dates do not parse) fails the `then.anyOf` of `jscalendar-event.json` and is dropped as `invalid`. Fix: accept `pidroid.app:rdate`, and a `pidroid.app:seriesMissing` marker.
2. A timed event with no or an unknown `eventTimezone` is written as floating time that is really UTC. Fix: set `timeZone: "Etc/UTC"`.
4. The generated `device-sources.ts` (about 77 KB) is inlined into every built-in that imports `pidroid:device`. Share one instance or load schemas lazily before the next source.
5. `ext-test.ts` mocks `notify` as `{shown: "activity"}`; the real op answers `"notification"`.
6. `emulator-selftest.sh`'s `flock 9` has no timeout; use `flock -w 1800`.

Also deferred: the share/open_url details gap, to add to the plan's Known gaps; every other deferred minor stays in section 5.
